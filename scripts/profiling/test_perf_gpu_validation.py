"""Native renderer validation must test the pinned revision and fail on empty suites."""
from pathlib import Path
import tempfile
import unittest

import perf_workloads

validation = perf_workloads.module("gpu_native_validation_test", "validate-gpu.py")


class ValidationTests(unittest.TestCase):
    def test_native_tests_choose_the_host_renderer(self):
        for host, packages in (("Darwin", ["gpui_renderer_metal"]), ("Linux", ["gpui_renderer_wgpu"]),
                               ("Windows", ["gpui_renderer_d3d11", "gpui_platform_windows"])):
            with self.subTest(host=host):
                self.assertEqual([argv for _, argv in validation.native_tests(host)],
                                 [["-p", package, "--features", "test-support", "--lib"] for package in packages])
        with self.assertRaisesRegex(ValueError, "unsupported"):
            validation.native_tests("Unknown")

    def test_zero_executed_tests_fail_closed(self):
        with self.assertRaisesRegex(ValueError, "zero"):
            validation.require_executed_tests("test result: ok. 0 passed; 0 failed; 3 filtered out")
        self.assertEqual(validation.require_executed_tests("test result: ok. 2 passed; 0 failed"), 2)

    def test_mismatched_dependency_pins_fail_before_testing_another_renderer(self):
        url = "https://example.invalid/gpui.git"
        pinned = f'source = "git+{url}?rev=same#same"'
        pins = "\n".join(f'{name} = {{ git = "{url}", rev = "same" }}'
                         for name in ("gpui", "gpui_platform", "gpui_renderer_wgpu"))
        packages = {"gpui": pinned, "gpui-macros": pinned, "gpui_renderer_wgpu": pinned,
                    "xim-parser": f'source = "git+{url}/xim.git?rev=1#1"',
                    "serde": 'source = "registry+https://github.com/rust-lang/crates.io-index"'}

        def check(manifest=f"[workspace.dependencies]\n{pins}\n", **overrides):
            with tempfile.TemporaryDirectory() as tmp:
                lock = "version = 4\n" + "".join(
                    f'\n[[package]]\nname = "{name}"\nversion = "0.1.0"\n{source}\n'
                    for name, source in {**packages, **overrides}.items())
                (Path(tmp) / "Cargo.toml").write_text(manifest, encoding="utf-8")
                (Path(tmp) / "Cargo.lock").write_text(lock, encoding="utf-8")
                return validation.pinned_renderer(Path(tmp) / "Cargo.toml", Path(tmp) / "Cargo.lock")

        self.assertEqual(check(), (url, "same"))
        mismatched = pins.replace('rev = "same"', 'rev = "other"', 1)
        with self.assertRaisesRegex(ValueError, "same pinned revision"):
            check(f"[workspace.dependencies]\n{mismatched}\n")
        with self.assertRaisesRegex(ValueError, "must not be patched"):
            check(f'[workspace.dependencies]\n{pins}\n[patch."{url}"]\ngpui_renderer_wgpu = {{ path = "vendor" }}\n')
        with self.assertRaisesRegex(ValueError, r"outside same: \['gpui_renderer_wgpu'\]"):
            check(gpui_renderer_wgpu="")
        with self.assertRaisesRegex(ValueError, r"outside same: \['serde'\]"):
            check(serde=f'source = "git+{url}?rev=old#old"')


if __name__ == "__main__":
    unittest.main()
