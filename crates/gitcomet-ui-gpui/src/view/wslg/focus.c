// WSLg presents each Linux surface as a separate RemoteApp window. Only
// Windows can bring one of those windows to the foreground. All geometry
// belongs to the Linux compositor. Never move or resize a RemoteApp proxy.
//
// Built with Clang's freestanding Windows target. Both supported targets
// (x64 and ARM64) use the native 64-bit Windows calling convention.
#include <stddef.h>
#include <stdint.h>

typedef void *Handle;
typedef unsigned long DWORD;
#define IMPORT __declspec(dllimport)
IMPORT Handle GetStdHandle(DWORD);
IMPORT int ReadFile(Handle, void *, DWORD, DWORD *, void *);
IMPORT int WriteFile(Handle, const void *, DWORD, DWORD *, void *);
IMPORT void ExitProcess(unsigned);
IMPORT Handle FindWindowExW(Handle, Handle, const wchar_t *, const wchar_t *);
IMPORT int GetWindowTextW(Handle, wchar_t *, int);
IMPORT int GetClassNameW(Handle, wchar_t *, int);
IMPORT Handle GetForegroundWindow(void);
IMPORT int SetForegroundWindow(Handle);
IMPORT int IsWindowVisible(Handle);
IMPORT int IsIconic(Handle);
IMPORT int ShowWindowAsync(Handle, int);

static const wchar_t remote_app[] = L"RAIL_WINDOW";
enum { remote_app_len = sizeof(remote_app) / sizeof(*remote_app) - 1 };

static Handle find_window(uint64_t tag) {
    // Two windows may have identical titles. Read only the temporary
    // zero-width prefix written by title_prefix in host.rs.
    Handle window = NULL;
    while ((window = FindWindowExW(NULL, window, remote_app, NULL)) != NULL) {
        wchar_t title[65];
        if (GetWindowTextW(window, title, 65) != 64 || !IsWindowVisible(window))
            continue;
        int i = 0;
        while (i < 64 && title[i] == 0x200b + ((tag >> i) & 1))
            ++i;
        if (i == 64)
            return window;
    }
    return NULL;
}

static int is_remote_app(Handle window) {
    wchar_t name[remote_app_len + 2];
    if (GetClassNameW(window, name, remote_app_len + 2) != remote_app_len)
        return 0;
    for (int i = 0; i < remote_app_len; ++i)
        if (name[i] != remote_app[i])
            return 0;
    return 1;
}

static int activate(Handle source, Handle target) {
    // A user switching to another application always wins. The caller
    // rechecks for newer input between attempts, including after restore.
    if (GetForegroundWindow() != source || !is_remote_app(source) || !is_remote_app(target))
        return 1;
    if (IsIconic(target)) {
        if (GetForegroundWindow() == source)
            ShowWindowAsync(target, 9); // SW_RESTORE
        return 0;
    }
    return GetForegroundWindow() != source || SetForegroundWindow(target);
}

// A private pipe carries two little-endian 64-bit words per request and
// one per reply. (0, 0) acknowledges startup. A zero first word looks up
// a tag, otherwise the words are source and target HWNDs.
void run(void) {
    Handle input = GetStdHandle((DWORD)-10);
    Handle output = GetStdHandle((DWORD)-11);
    for (;;) {
        uint64_t request[2];
        DWORD count;
        for (DWORD offset = 0; offset < sizeof(request); offset += count) {
            if (!ReadFile(input, (char *)request + offset, sizeof(request) - offset, &count, NULL) || !count)
                ExitProcess(0);
        }
        uint64_t result = 0;
        if (request[0])
            result = activate((Handle)request[0], (Handle)request[1]);
        else if (request[1])
            result = (uint64_t)find_window(request[1]);
        if (!WriteFile(output, &result, sizeof(result), &count, NULL) || count != sizeof(result))
            ExitProcess(0);
    }
}
