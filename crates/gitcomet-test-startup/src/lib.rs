//! Process setup for test binaries, which have no launch of their own.
//! `gitcomet-core`'s `test-support` feature links it.

/// Give test binaries the descriptor headroom that `AppLaunch` gives the app.
///
/// libtest runs one test per core in one process, and each Git operation holds
/// several descriptors, so many cores exceed the usual soft limit of 1024.
/// Before `main` no test is running yet, whichever one opens a repository first.
#[ctor::ctor(unsafe)]
fn raise_descriptor_limit_before_main() {
    // Without the headroom, a test that needs it reports the exhaustion.
    let _ = gitcomet_base::platform::resource_limits::ensure_file_descriptor_headroom();
}
