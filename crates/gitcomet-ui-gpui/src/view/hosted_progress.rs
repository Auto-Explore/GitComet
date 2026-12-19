//! An extension's progress card: what it last reported, and the speed the
//! host works out from its byte counts.
use super::operation_progress::{OperationProgressDetail, format_elapsed};
use gitcomet_extension_api::{ProgressCardSpec, ProgressDetail, ProgressUpdate};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

/// A speed needs this long between the two counts it is worked out from.
const SPEED_SAMPLE_EVERY: Duration = Duration::from_secs(1);

pub(super) struct HostedProgress {
    pub(super) id: u64,
    pub(super) spec: ProgressCardSpec,
    started: SystemTime,
    update: Option<ProgressUpdate>,
    speed: TransferSpeed,
    /// The last transfer update, written out once for every paint.
    transfer: Option<TransferText>,
    /// Set by a handle dropped without an `App` to remove the card with.
    released: Rc<Cell<bool>>,
}

/// A transfer's two sizes and its speed, written out for the card.
struct TransferText {
    done: String,
    total: String,
    throughput: Option<String>,
}

impl HostedProgress {
    pub(super) fn new(
        id: u64,
        spec: ProgressCardSpec,
        started: SystemTime,
        released: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            id,
            spec,
            started,
            update: None,
            speed: TransferSpeed::default(),
            transfer: None,
            released,
        }
    }

    pub(super) fn is_released(&self) -> bool {
        self.released.get()
    }

    pub(super) fn set(&mut self, update: ProgressUpdate, now: Instant) {
        self.transfer = match update.detail {
            Some(ProgressDetail::Transfer { done, total }) => {
                self.speed.observe(done, now);
                Some(TransferText {
                    done: format_bytes(done),
                    total: format_bytes(total),
                    throughput: self
                        .speed
                        .bytes_per_second
                        .map(|speed| format!("{}/s", format_bytes(speed))),
                })
            }
            Some(ProgressDetail::Count(_)) | None => {
                self.speed = TransferSpeed::default();
                None
            }
        };
        self.update = Some(update);
    }

    pub(super) fn phase(&self) -> &str {
        self.update
            .as_ref()
            .map_or("Starting…", |update| &update.phase)
    }

    pub(super) fn percent(&self) -> Option<u8> {
        self.update
            .as_ref()?
            .percent
            .map(|percent| percent.min(100))
    }

    pub(super) fn elapsed(&self, now: SystemTime) -> String {
        format_elapsed(now.duration_since(self.started).unwrap_or_default())
    }

    /// The row under the bar.
    pub(super) fn detail(&self) -> Option<OperationProgressDetail<'_>> {
        match self.update.as_ref()?.detail? {
            ProgressDetail::Count(count) => Some(OperationProgressDetail::Count(count)),
            ProgressDetail::Transfer { .. } => {
                self.transfer
                    .as_ref()
                    .map(|text| OperationProgressDetail::Bytes {
                        done: &text.done,
                        total: &text.total,
                        throughput: text.throughput.as_deref(),
                    })
            }
        }
    }
}

/// Bytes a second over the last sample, from the counts an extension reports.
#[derive(Default)]
struct TransferSpeed {
    sample: Option<(Instant, u64)>,
    bytes_per_second: Option<u64>,
}

impl TransferSpeed {
    fn observe(&mut self, done: u64, now: Instant) {
        let Some((at, before)) = self.sample else {
            self.sample = Some((now, done));
            return;
        };
        // A count that went back is a transfer started again.
        let Some(moved) = done.checked_sub(before) else {
            *self = Self {
                sample: Some((now, done)),
                bytes_per_second: None,
            };
            return;
        };
        let elapsed = now.saturating_duration_since(at);
        if elapsed < SPEED_SAMPLE_EVERY {
            return;
        }
        self.bytes_per_second = Some((moved as f64 / elapsed.as_secs_f64()) as u64);
        self.sample = Some((now, done));
    }
}

/// A size as Git writes one in its own progress: `512 bytes`, `1.20 MiB`.
pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let scaled = |unit: u64, name: &str| {
        // Hundredths, truncated as Git truncates them.
        let hundredths = (bytes % unit) as u128 * 100 / unit as u128;
        format!("{}.{hundredths:02} {name}", bytes / unit)
    };
    match bytes {
        GIB.. => scaled(GIB, "GiB"),
        MIB.. => scaled(MIB, "MiB"),
        KIB.. => scaled(KIB, "KiB"),
        _ => format!("{bytes} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> HostedProgress {
        HostedProgress::new(
            1,
            ProgressCardSpec {
                title: "Downloading update…".into(),
                subtitle: "Example 1.2.3".into(),
                stop: None,
            },
            SystemTime::UNIX_EPOCH,
            Rc::new(Cell::new(false)),
        )
    }

    fn transfer(done: u64, total: u64) -> ProgressUpdate {
        ProgressUpdate {
            phase: "Receiving".into(),
            percent: Some((done * 100 / total) as u8),
            detail: Some(ProgressDetail::Transfer { done, total }),
        }
    }

    #[test]
    fn sizes_read_as_gits_do() {
        assert_eq!(format_bytes(0), "0 bytes");
        assert_eq!(format_bytes(1023), "1023 bytes");
        assert_eq!(format_bytes(1024), "1.00 KiB");
        assert_eq!(format_bytes(1_258_291), "1.19 MiB");
        assert_eq!(format_bytes(3 * (1 << 30) + (1 << 29)), "3.50 GiB");
        assert_eq!(format_bytes(u64::MAX), "17179869183.99 GiB");
    }

    #[test]
    fn a_card_says_starting_until_its_first_update() {
        let card = card();
        assert_eq!(card.phase(), "Starting…");
        assert_eq!(card.percent(), None);
        assert_eq!(card.detail(), None);
    }

    #[test]
    fn a_transfer_shows_both_sizes_and_a_speed_once_a_second_has_passed() {
        let mut card = card();
        let start = Instant::now();
        card.set(transfer(0, 4 << 20), start);
        card.set(
            transfer(1 << 20, 4 << 20),
            start + Duration::from_millis(400),
        );
        assert_eq!(
            card.detail(),
            Some(OperationProgressDetail::Bytes {
                done: "1.00 MiB",
                total: "4.00 MiB",
                throughput: None,
            }),
            "no speed from less than a second"
        );
        card.set(transfer(2 << 20, 4 << 20), start + Duration::from_secs(2));
        assert_eq!(
            card.detail(),
            Some(OperationProgressDetail::Bytes {
                done: "2.00 MiB",
                total: "4.00 MiB",
                throughput: Some("1.00 MiB/s"),
            })
        );
        assert_eq!(card.percent(), Some(50));
    }

    #[test]
    fn a_transfer_started_again_forgets_its_speed_and_a_percent_stops_at_100() {
        let mut card = card();
        let start = Instant::now();
        card.set(transfer(0, 100), start);
        card.set(transfer(80, 100), start + Duration::from_secs(1));
        let speed = |card: &HostedProgress| match card.detail() {
            Some(OperationProgressDetail::Bytes { throughput, .. }) => {
                throughput.map(str::to_owned)
            }
            other => panic!("not a transfer: {other:?}"),
        };
        assert_eq!(speed(&card).as_deref(), Some("80 bytes/s"));
        card.set(transfer(10, 100), start + Duration::from_secs(2));
        assert_eq!(speed(&card), None);
        card.set(
            ProgressUpdate {
                phase: "Verifying".into(),
                percent: Some(250),
                detail: Some(ProgressDetail::Count(7)),
            },
            start + Duration::from_secs(3),
        );
        assert_eq!(card.percent(), Some(100));
        assert_eq!(card.detail(), Some(OperationProgressDetail::Count(7)));
    }
}
