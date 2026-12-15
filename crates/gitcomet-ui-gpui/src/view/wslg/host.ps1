# One Windows interop process per WSLg application. The input protocol contains
# only generated window IDs and signed coordinates. Never evaluate input as code.
$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

public class GitCometWindows {
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder title, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int w, int h, uint flags);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    delegate void WinEvent(IntPtr hook, uint ev, IntPtr hwnd, int obj, int child, uint thread, uint time);
    [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint first, uint last, IntPtr module, WinEvent callback, uint pid, uint thread, uint flags);
    [DllImport("user32.dll")] static extern bool UnhookWinEvent(IntPtr hook);
    struct Rect { public int Left, Top, Right, Bottom; }

    static readonly Dictionary<string, GitCometWindows> windows = new Dictionary<string, GitCometWindows>();
    readonly string id;
    readonly IntPtr hwnd, hook;
    readonly WinEvent callback;
    readonly System.Windows.Forms.Timer resume = new System.Windows.Forms.Timer { Interval = 100 };
    readonly System.Windows.Forms.Timer flush = new System.Windows.Forms.Timer { Interval = 50 };
    bool pending;
    Point? last;
    Point? original;
    Point restored;
    int restoredAt;
    bool suspended;

    GitCometWindows(string id, IntPtr hwnd) {
        this.id = id;
        this.hwnd = hwnd;
        uint pid;
        GetWindowThreadProcessId(hwnd, out pid);
        // EVENT_OBJECT_LOCATIONCHANGE, restricted to this RemoteApp process.
        callback = OnMove;
        if (pid != 0) hook = SetWinEventHook(0x800B, 0x800B, IntPtr.Zero, callback, pid, 0, 0);
        resume.Tick += (s, e) => {
            resume.Stop();
            if (last.HasValue) Restore(last.Value.X, last.Value.Y);
            Report();
        };
        flush.Tick += (s, e) => {
            if (pending) SendPosition();
            else flush.Stop();
        };
    }

    void OnMove(IntPtr h, uint ev, IntPtr window, int obj, int child, uint thread, uint time) {
        if (window == hwnd && obj == 0 && child == 0) Report();
    }

    bool NormalBounds(out Rect r) {
        if (!GetWindowRect(hwnd, out r) || IsIconic(hwnd) || IsZoomed(hwnd)) return false;
        // Wayland fullscreen covers the monitor but does not set IsZoomed.
        Rectangle screen = Screen.FromHandle(hwnd).Bounds;
        return r.Right - r.Left != screen.Width || r.Bottom - r.Top != screen.Height;
    }

    void Report() {
        Rect r;
        if (!NormalBounds(out r)) {
            suspended = true;
            return;
        }
        // After restoring, the RAIL client first returns to the Windows
        // bounds and then asynchronously replays the compositor's origin.
        if (suspended) {
            suspended = false;
            if (last.HasValue) resume.Start();
        }
        if (resume.Enabled) {
            // Dragging a maximized window back to normal is an explicit move.
            if (Control.MouseButtons == MouseButtons.None) return;
            resume.Stop();
        }
        Point p = new Point(r.Left, r.Top);
        // The last mapping event can replay WSLg's original coordinates
        // immediately after a successful move. Correct that exact replay
        // once. Any other movement belongs to the user.
        if (original.HasValue && p != restored) {
            bool replay = p == original && unchecked((uint)(Environment.TickCount - restoredAt)) < 300;
            original = null;
            if (replay && MoveTo(restored)) p = restored;
        }
        if (p == last) return;
        last = p;
        // Send isolated moves immediately. During a drag, forward the
        // latest position at most once per tick, including the final one.
        if (flush.Enabled) {
            pending = true;
        } else {
            SendPosition();
            flush.Start();
        }
    }

    void SendPosition() {
        pending = false;
        Console.WriteLine("position {0} {1} {2}", id, last.Value.X, last.Value.Y);
    }

    static Point VisiblePosition(Rect r, int x, int y) {
        int width = r.Right - r.Left;
        int height = r.Bottom - r.Top;
        // Keep a deliberate placement straddling monitors. The Xwayland
        // surface can include a 32px shadow above a fully visible title.
        foreach (Screen screen in Screen.AllScreens) {
            Rectangle area = screen.WorkingArea;
            if (x <= area.Right - 160 && (long)x + width >= area.Left + 160 &&
                y >= area.Top - 32 && y <= area.Bottom - 64) return new Point(x, y);
        }
        // If the title is no longer reachable, fit the window onto the
        // nearest remaining display without resizing it.
        Rectangle work = Screen.FromPoint(new Point(x, y)).WorkingArea;
        return new Point(Math.Max(work.Left, Math.Min(x, work.Right - width)),
                         Math.Max(work.Top, Math.Min(y, work.Bottom - height)));
    }

    void Restore(int x, int y) {
        Rect r;
        if (!NormalBounds(out r)) {
            last = new Point(x, y);
            return;
        }
        restored = VisiblePosition(r, x, y);
        restoredAt = Environment.TickCount;
        if (MoveTo(restored)) original = new Point(r.Left, r.Top);
    }

    bool MoveTo(Point p) {
        // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE. GPUI owns the size.
        return SetWindowPos(hwnd, IntPtr.Zero, p.X, p.Y, 0, 0, 0x15);
    }

    static IntPtr Find(string id) {
        // The title may have a distro suffix and several windows can show
        // the same repository. Match only our temporary random prefix.
        string prefix = "[" + id + "] ";
        var title = new StringBuilder(prefix.Length + 1);
        IntPtr hwnd = IntPtr.Zero;
        while ((hwnd = FindWindowEx(IntPtr.Zero, hwnd, "RAIL_WINDOW", null)) != IntPtr.Zero) {
            GetWindowText(hwnd, title, title.Capacity);
            // The title can arrive before RemoteApp applies its initial
            // placement. Wait for the mapped surface before moving it.
            if (title.ToString() == prefix && IsWindowVisible(hwnd)) return hwnd;
        }
        return IntPtr.Zero;
    }

    static void Handle(string line) {
        string[] fields = line.Split(' ');
        string id = fields[1];
        GitCometWindows source, target;
        switch (fields[0]) {
        case "watch":
            IntPtr hwnd = Find(id);
            if (hwnd == IntPtr.Zero) {
                Console.WriteLine("pending");
                return;
            }
            target = windows[id] = new GitCometWindows(id, hwnd);
            if (fields.Length == 4) target.Restore(int.Parse(fields[2]), int.Parse(fields[3]));
            Console.WriteLine("ready");
            target.Report();
            break;
        case "forget":
            if (windows.TryGetValue(id, out target)) {
                UnhookWinEvent(target.hook);
                if (target.pending) target.SendPosition();
                target.resume.Dispose();
                target.flush.Dispose();
                windows.Remove(id);
            }
            Console.WriteLine("ready");
            break;
        case "focus":
            if (windows.TryGetValue(id, out source) && windows.TryGetValue(fields[2], out target)
                    && GetForegroundWindow() == source.hwnd) {
                if (IsIconic(target.hwnd)) {
                    ShowWindowAsync(target.hwnd, 9); // SW_RESTORE
                    // The client rechecks input and ownership after the remap.
                    Console.WriteLine("pending");
                    return;
                }
                if (GetForegroundWindow() == source.hwnd && !SetForegroundWindow(target.hwnd)) {
                    Console.WriteLine("pending");
                    return;
                }
            }
            Console.WriteLine("ready");
            break;
        }
    }

    public static void Run() {
        SetThreadDpiAwarenessContext(new IntPtr(-4)); // per-monitor physical pixels
        // Marshal stdin commands and out-of-context WinEvents onto the same
        // message loop. Idle windows need no polling or round trips to Linux.
        using (var dispatcher = new Control()) {
            dispatcher.CreateControl();
            var input = new Thread(() => {
                string line;
                while ((line = Console.ReadLine()) != null)
                    dispatcher.Invoke(new Action<string>(Handle), line);
                dispatcher.Invoke(new Action(Application.ExitThread));
            });
            input.IsBackground = true;
            input.Start();
            Console.WriteLine("ready");
            Application.Run();
        }
    }
}
'@
[GitCometWindows]::Run()
