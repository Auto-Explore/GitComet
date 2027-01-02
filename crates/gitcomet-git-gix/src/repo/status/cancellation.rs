#[cfg(not(test))]
pub(super) fn progress() -> gix::progress::Discard {
    gix::progress::Discard
}

#[cfg(test)]
pub(super) use test_progress::progress;

/// Pause inside gix's actual index walk and count visited entries. Each scan
/// captures its calling thread's hook, avoiding interference between tests.
#[cfg(test)]
pub(super) mod test_progress {
    use gix::progress::{Count, Id, MessageLevel, Progress, Step, StepShared, Unit};
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    thread_local! { static HOOK: RefCell<Option<Arc<ScanHook>>> = const { RefCell::new(None) }; }

    pub(in crate::repo::status) struct ScanHook {
        pub visited: StepShared,
        pub started: mpsc::Sender<()>,
        pub resume: Mutex<mpsc::Receiver<()>>,
    }

    pub(in crate::repo::status) fn with_hook<T>(
        hook: Arc<ScanHook>,
        scan: impl FnOnce() -> T,
    ) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                HOOK.with(|slot| slot.replace(None));
            }
        }
        HOOK.with(|slot| {
            assert!(slot.replace(Some(hook)).is_none());
        });
        let _reset = Reset;
        scan()
    }

    pub(in crate::repo::status) struct ScanProgress {
        hook: Option<Arc<ScanHook>>,
        discard: gix::progress::Discard,
    }
    pub(in crate::repo::status) fn progress() -> ScanProgress {
        ScanProgress {
            hook: HOOK.with(|slot| slot.borrow().clone()),
            discard: gix::progress::Discard,
        }
    }
    impl Count for ScanProgress {
        fn set(&self, step: Step) {
            self.counter().store(step, Ordering::Relaxed);
        }
        fn step(&self) -> Step {
            self.counter().load(Ordering::Relaxed)
        }
        fn inc_by(&self, step: Step) {
            self.counter().fetch_add(step, Ordering::Relaxed);
        }
        fn counter(&self) -> StepShared {
            self.hook
                .as_ref()
                .map_or_else(|| self.discard.counter(), |hook| Arc::clone(&hook.visited))
        }
    }
    impl Progress for ScanProgress {
        fn init(&mut self, max: Option<Step>, unit: Option<Unit>) {
            self.discard.init(max, unit);
            if let Some(hook) = &self.hook {
                hook.started.send(()).unwrap();
                let _ = hook
                    .resume
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
            }
        }
        fn set_name(&mut self, name: String) {
            self.discard.set_name(name);
        }
        fn name(&self) -> Option<String> {
            self.discard.name()
        }
        fn id(&self) -> Id {
            self.discard.id()
        }
        fn message(&self, level: MessageLevel, message: String) {
            self.discard.message(level, message);
        }
    }
}
