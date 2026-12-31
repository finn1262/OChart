//! TradingView-style grouped timeframe menu logic (P3-01..P3-08, P3-13).
//!
//! Pure functions in this module decide which intervals a source can actually deliver and how
//! user-entered interval text is validated; [`crate::ui_shell::timeframe_menu`] renders them with
//! OChart's own UI primitives.

use ochart_adapters::{ExtendedIntervalSource, TradeHistorySupport, VenueDescriptor};
use ochart_core::{MAX_MINUTES_PER_BAR, Timeframe};

/// Placeholder of the interval search / custom-entry textbox.
pub const SEARCH_PLACEHOLDER: &str = "Search or add: 5m, 2h, 1D";

/// Honest availability and provenance of one interval on the active source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IntervalAvailability {
    /// The interval can be built from this source; `note` describes its provenance or limits.
    Enabled {
        /// Provenance / history-reach note shown in the menu.
        note: String,
    },
    /// The source cannot build this interval; `note` explains why.
    Disabled {
        /// Plain-language explanation shown in the menu and tooltip.
        note: String,
    },
}

impl IntervalAvailability {
    /// Whether the interval is selectable.
    pub fn enabled(&self) -> bool {
        matches!(self, Self::Enabled { .. })
    }

    /// Explanation attached to the interval.
    pub fn note(&self) -> &str {
        match self {
            Self::Enabled { note } | Self::Disabled { note } => note,
        }
    }
}

/// One rendered row of the compact dropdown or the Edit list view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    /// Section heading (`FAVOURITES`, `SECONDS`, ...) or `None`.
    pub group: Option<&'static str>,
    /// Interval represented by the row.
    pub timeframe: Timeframe,
    /// Whether the active source can build this interval.
    pub enabled: bool,
    /// Whether the interval is starred (a persisted favourite).
    pub starred: bool,
    /// Whether the interval is checked for display in the menu.
    pub shown: bool,
    /// Active pane's interval (for the check mark).
    pub active: Timeframe,
    /// Honest provenance or disabled explanation.
    pub note: String,
}

impl MenuRow {
    /// UI display code (`1D`, `1W`, `1M`, ...).
    pub fn label(&self) -> String {
        self.timeframe.display_code()
    }

    /// Whether this row is the active pane's interval.
    pub fn is_active(&self) -> bool {
        self.active == self.timeframe
    }
}

/// Parses arbitrary custom interval text into a validated [`Timeframe`].
///
/// Accepts `<n>s`, `<n>m`, `<n>h`, `<n>D`, `<n>W`, `<n>M`, `<n>T`, `<n>R` (plus `1D`/`1W`
/// aliases and bare integers as minutes, matching TradingView's keyboard entry). Returns an
/// inline-ready error string describing the accepted forms for invalid input.
pub fn parse_custom_interval(input: &str) -> Result<Timeframe, String> {
    let trimmed = input.trim();
    let bounds_help = String::from(
        "Expected <N>s (1-86400), <N>m (1-10000), <N>h (1-2400), <N>D (1-36500), <N>W (1-5214), <N>M (1-120), <N>T or <N>R (1-1000000).",
    );
    if trimmed.is_empty() {
        return Err(bounds_help);
    }
    if trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return match trimmed.parse::<u32>() {
            Ok(0) => Err(format!("Interval count must be at least 1. {bounds_help}")),
            Ok(count) if count <= MAX_MINUTES_PER_BAR => {
                Ok(Timeframe::minutes(count).expect("validated minute count"))
            }
            _ => Err(format!(
                "Minute count must be 1-{MAX_MINUTES_PER_BAR}. {bounds_help}"
            )),
        };
    }
    let digits = trimmed.len().saturating_sub(1);
    let suffix = &trimmed[digits..];
    let parsed_count = trimmed
        .get(..digits)
        .filter(|digits| {
            !digits.is_empty()
                && !(digits.len() > 1 && digits.starts_with('0'))
                && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
        .and_then(|digits| digits.parse::<u32>().ok());
    if matches!(suffix, "s" | "m" | "h" | "D" | "W" | "M" | "T" | "R") {
        if parsed_count == Some(0) {
            return Err(format!("Interval count must be at least 1. {bounds_help}"));
        }
        if let Some(count) = parsed_count {
            let valid = match suffix {
                "s" => Timeframe::seconds(count).is_some(),
                "m" => Timeframe::minutes(count).is_some(),
                "h" => Timeframe::hours(count).is_some(),
                "D" => Timeframe::days(count).is_some(),
                "W" => Timeframe::weeks(count).is_some(),
                "M" => Timeframe::months(count).is_some(),
                "T" => Timeframe::ticks(count).is_some(),
                "R" => Timeframe::ranges(count).is_some(),
                _ => false,
            };
            if !valid {
                return Err(format!("{trimmed} is out of range. {bounds_help}"));
            }
        }
    }
    trimmed.parse::<Timeframe>().map_err(|error| {
        let hint = if trimmed.starts_with('0') {
            String::from("Leading zeros are not accepted. ")
        } else {
            String::new()
        };
        format!("{hint}{error}. {bounds_help}")
    })
}

/// Serialises starred interval favourites in canonical storage codes for `app-prefs.conf`.
pub fn format_favourites(items: &[Timeframe]) -> String {
    items
        .iter()
        .map(|tf| tf.code())
        .collect::<Vec<_>>()
        .join(",")
}

/// Parses a comma-separated `app-prefs.conf` favourites value, ignoring invalid or duplicate
/// entries so a corrupt line never blocks startup.
pub fn parse_favourites(text: &str) -> Vec<Timeframe> {
    let mut out = Vec::new();
    for token in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if let Ok(tf) = token.parse::<Timeframe>()
            && !out.contains(&tf)
        {
            out.push(tf);
        }
    }
    out
}

/// Honest capability of `timeframe` on the active source.
///
/// Demo and imported datasets have no venue trade feed, so second, tick and range intervals
/// are disabled with an explanation. Live venues use the descriptor's
/// [`VenueDescriptor::extended_interval_source`] and [`VenueDescriptor::trade_history_note`].
pub fn interval_capability(
    descriptor: Option<&VenueDescriptor>,
    is_live_source: bool,
    timeframe: Timeframe,
) -> IntervalAvailability {
    if !is_live_source {
        if crate::trade_bars::uses_trade_feed(timeframe) {
            return IntervalAvailability::Disabled {
                note: String::from(
                    "No venue trade feed on DEMO / DATASET; live venue trades are required",
                ),
            };
        }
        return IntervalAvailability::Enabled {
            note: String::from("Derived from local history"),
        };
    }
    let Some(descriptor) = descriptor else {
        return IntervalAvailability::Disabled {
            note: String::from("Venue adapter unavailable"),
        };
    };
    match descriptor.extended_interval_source(timeframe) {
        ExtendedIntervalSource::Candle { base } => {
            let note = if base == timeframe {
                format!("Native {} candles", descriptor.id().to_ascii_uppercase())
            } else {
                format!("Aggregated from {} candles", base.display_code())
            };
            IntervalAvailability::Enabled { note }
        }
        ExtendedIntervalSource::Trades => {
            let mut note = format!(
                "Built from raw trades ({})",
                descriptor.trade_history().code()
            );
            let history = descriptor.trade_history_note().trim();
            if !history.is_empty() {
                note.push_str(" — ");
                note.push_str(history);
            }
            match descriptor.trade_history() {
                TradeHistorySupport::StreamOnly => {
                    note.push_str(" — live trades only, no REST history");
                }
                TradeHistorySupport::Recent { max_trades } => {
                    note.push_str(&format!(
                        " — newest {max_trades} trades only, no older paging"
                    ));
                }
                TradeHistorySupport::TimeRange { .. } => {
                    note.push_str(" — older trades pageable");
                }
                TradeHistorySupport::None => {}
            }
            IntervalAvailability::Enabled { note }
        }
        ExtendedIntervalSource::Unsupported => IntervalAvailability::Disabled {
            note: if timeframe.is_seconds() || timeframe.is_trade_defined() {
                format!(
                    "{} does not publish a trade feed for {} bars",
                    descriptor.id().to_ascii_uppercase(),
                    if timeframe.is_seconds() {
                        "second"
                    } else if timeframe.is_tick() {
                        "tick"
                    } else {
                        "range"
                    }
                )
            } else {
                format!(
                    "{} cannot source {} candles",
                    descriptor.id().to_ascii_uppercase(),
                    timeframe.display_code()
                )
            },
        },
    }
}

fn make_row(
    group: Option<&'static str>,
    timeframe: Timeframe,
    favourites: &[Timeframe],
    shown: &[Timeframe],
    descriptor: Option<&VenueDescriptor>,
    is_live_source: bool,
    active: Timeframe,
) -> MenuRow {
    let capability = interval_capability(descriptor, is_live_source, timeframe);
    MenuRow {
        group,
        timeframe,
        enabled: capability.enabled(),
        starred: favourites.contains(&timeframe),
        shown: shown.contains(&timeframe),
        active,
        note: capability.note().to_owned(),
    }
}

/// Rows of the compact interval dropdown: starred favourites first, then the shown presets
/// grouped under SECONDS, MINUTES, HOURS, DAYS, TICKS, RANGES.
pub fn compact_rows(
    favourites: &[Timeframe],
    shown: &[Timeframe],
    descriptor: Option<&VenueDescriptor>,
    is_live_source: bool,
    active: Timeframe,
) -> Vec<MenuRow> {
    let mut rows = Vec::new();
    for timeframe in favourites {
        rows.push(make_row(
            Some("FAVOURITES"),
            *timeframe,
            favourites,
            shown,
            descriptor,
            is_live_source,
            active,
        ));
    }
    for (group, presets) in Timeframe::GROUPS {
        for timeframe in presets.iter().copied() {
            if shown.contains(&timeframe) || favourites.contains(&timeframe) {
                rows.push(make_row(
                    Some(group),
                    timeframe,
                    favourites,
                    shown,
                    descriptor,
                    is_live_source,
                    active,
                ));
            }
        }
    }
    rows
}

/// Rows of the Edit list view: every preset with its checkboxes and star buttons.
pub fn edit_list_rows(
    favourites: &[Timeframe],
    shown: &[Timeframe],
    descriptor: Option<&VenueDescriptor>,
    is_live_source: bool,
) -> Vec<MenuRow> {
    let mut rows = Vec::new();
    for (group, presets) in Timeframe::GROUPS {
        for timeframe in presets.iter().copied() {
            rows.push(make_row(
                Some(group),
                timeframe,
                favourites,
                shown,
                descriptor,
                is_live_source,
                Timeframe::M1,
            ));
        }
    }
    rows
}
