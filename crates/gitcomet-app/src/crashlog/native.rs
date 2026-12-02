#[cfg(target_os = "linux")]
#[path = "native/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "native/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "native/windows.rs"]
mod platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    #[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
    pub(in crate::crashlog) struct ProcessIdentity {
        pub(in crate::crashlog) pid: u32,
    }

    pub(in crate::crashlog) fn current() -> Option<ProcessIdentity> {
        None
    }

    pub(in crate::crashlog) fn find(_: &ProcessIdentity, _: u64) -> Option<super::NativeFault> {
        None
    }
}

use gitcomet_core::startup_exit::NativeFaultCode;
pub(super) use platform::{ProcessIdentity, current, find};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct NativeFault {
    pub(super) code: NativeFaultCode,
    pub(super) timestamp_unix_ms: u64,
    pub(super) time_is_event: bool,
    pub(super) faulting_module: Option<FaultingModule>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FaultingModule {
    pub(super) name: String,
    pub(super) offset: Option<u64>,
}
