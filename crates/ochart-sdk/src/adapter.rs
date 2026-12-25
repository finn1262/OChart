use std::fmt;

use ochart_core::{BarUpdate, SeriesKey, Time};

/// Version of the `DataAdapter` contract implemented by this crate.
///
/// Breaking changes to the contract increment this value and require compatibility notes.
pub const DATA_ADAPTER_CONTRACT_VERSION: u32 = 1;

/// Error reported by a data adapter while validating a request or fetching data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterError {
    message: String,
}

impl AdapterError {
    /// Creates an adapter error with a human-readable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The human-readable error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AdapterError {}

/// Declares which kinds of bar updates an adapter can emit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterCapabilities {
    history: bool,
    forming_updates: bool,
}

impl AdapterCapabilities {
    /// Creates a capability descriptor.
    pub const fn new(history: bool, forming_updates: bool) -> Self {
        Self {
            history,
            forming_updates,
        }
    }

    /// Whether the adapter emits completed history bars.
    pub const fn supports_history(&self) -> bool {
        self.history
    }

    /// Whether the adapter emits provisional forming-bar updates.
    pub const fn supports_forming_updates(&self) -> bool {
        self.forming_updates
    }
}

/// Static description of a data adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterDescriptor {
    id: String,
    display_name: String,
    contract_version: u32,
    capabilities: AdapterCapabilities,
}

impl AdapterDescriptor {
    /// Creates a descriptor using the current contract version.
    ///
    /// `id` must be non-empty and contain only lowercase ASCII letters, digits and hyphens.
    /// `display_name` must contain at least one non-whitespace character.
    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        capabilities: AdapterCapabilities,
    ) -> Result<Self, AdapterError> {
        let id = id.into();
        let display_name = display_name.into();
        let valid_id = !id.is_empty()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid_id {
            return Err(AdapterError::new(
                "adapter id must use lowercase ASCII letters, digits and '-'",
            ));
        }
        if display_name.trim().is_empty() {
            return Err(AdapterError::new("adapter display name must not be empty"));
        }
        Ok(Self {
            id,
            display_name,
            contract_version: DATA_ADAPTER_CONTRACT_VERSION,
            capabilities,
        })
    }

    /// Stable lowercase identifier of the adapter, for example "placeholder".
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Human-readable adapter name for display in the application.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Contract version this adapter was built against.
    pub const fn contract_version(&self) -> u32 {
        self.contract_version
    }

    /// Capabilities declared by the adapter.
    pub const fn capabilities(&self) -> AdapterCapabilities {
        self.capabilities
    }
}

/// Request for a bounded batch of bars for one series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    series: SeriesKey,
    limit: usize,
    end_time: Option<Time>,
}

impl FetchRequest {
    /// Creates a request for up to `limit` closed bars, ending at the adapter's default cutoff.
    pub const fn new(series: SeriesKey, limit: usize) -> Self {
        Self {
            series,
            limit,
            end_time: None,
        }
    }

    /// Sets the as-of cutoff instant in UTC epoch milliseconds.
    ///
    /// Closed bars emitted for the request must be fully completed at or before this instant.
    /// When the adapter emits a forming update, it is for the timeframe bucket that contains this
    /// instant. When unset, the adapter documents its own default cutoff (the placeholder adapter
    /// uses a fixed deterministic instant).
    pub const fn with_end_time(mut self, end_time: Time) -> Self {
        self.end_time = Some(end_time);
        self
    }

    /// The series to fetch.
    pub const fn series(&self) -> &SeriesKey {
        &self.series
    }

    /// Maximum number of closed bars requested.
    pub const fn limit(&self) -> usize {
        self.limit
    }

    /// Optional as-of cutoff instant in UTC epoch milliseconds.
    pub const fn end_time(&self) -> Option<Time> {
        self.end_time
    }
}

/// Receives bar updates emitted by a data adapter.
pub trait BarSink {
    /// Handles one closed or forming update.
    fn on_update(&mut self, update: BarUpdate);
}

/// Contract implemented by every data source adapter.
///
/// Adapters are synchronous and callback-driven. Threading, queues and cancellation are owned by
/// the composition root, so adapter implementations stay deterministic and easy to test.
///
/// # Compatibility
///
/// This is contract version `DATA_ADAPTER_CONTRACT_VERSION` (currently 1). Adding a defaulted
/// method is non-breaking; removing or changing an existing method increments the version and
/// needs a compatibility note and ADR.
///
/// # Examples
///
/// ```
/// use ochart_core::{BarUpdate, ClosedBar, SeriesKey, Timeframe};
/// use ochart_sdk::{
///     AdapterCapabilities, AdapterDescriptor, AdapterError, BarSink, DataAdapter, FetchRequest,
/// };
///
/// struct OneBarAdapter {
///     descriptor: AdapterDescriptor,
/// }
///
/// impl OneBarAdapter {
///     fn new() -> Result<Self, AdapterError> {
///         let descriptor = AdapterDescriptor::new(
///             "one-bar",
///             "One bar example",
///             AdapterCapabilities::new(true, false),
///         )?;
///         Ok(Self { descriptor })
///     }
/// }
///
/// impl DataAdapter for OneBarAdapter {
///     fn descriptor(&self) -> &AdapterDescriptor {
///         &self.descriptor
///     }
///
///     fn fetch(
///         &self,
///         request: &FetchRequest,
///         sink: &mut dyn BarSink,
///     ) -> Result<(), AdapterError> {
///         if request.limit() == 0 {
///             return Ok(());
///         }
///         let bar = ClosedBar::new(60_000, 10.0, 12.0, 9.0, 11.0, 5.0)
///             .map_err(|error| AdapterError::new(error.to_string()))?;
///         sink.on_update(BarUpdate::Closed(request.series().clone(), bar));
///         Ok(())
///     }
/// }
///
/// struct CountSink(usize);
///
/// impl BarSink for CountSink {
///     fn on_update(&mut self, _update: BarUpdate) {
///         self.0 += 1;
///     }
/// }
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let adapter = OneBarAdapter::new()?;
///     let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1)?;
///     let mut sink = CountSink(0);
///     adapter.fetch(&FetchRequest::new(series, 1), &mut sink)?;
///     assert_eq!(sink.0, 1);
///     Ok(())
/// }
/// ```
pub trait DataAdapter {
    /// Returns the static description of this adapter.
    fn descriptor(&self) -> &AdapterDescriptor;

    /// Fetches bar updates for `request` and emits them to `sink`.
    ///
    /// Events are emitted in chronological order with closed bars before the forming update.
    /// Errors must leave the caller free to discard any partial output.
    fn fetch(&self, request: &FetchRequest, sink: &mut dyn BarSink) -> Result<(), AdapterError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_core::Timeframe;

    #[test]
    fn descriptor_validates_id_and_name() {
        let capabilities = AdapterCapabilities::new(true, false);
        let descriptor = AdapterDescriptor::new("demo-source", "Demo Source", capabilities)
            .expect("valid descriptor");
        assert_eq!(descriptor.id(), "demo-source");
        assert_eq!(descriptor.display_name(), "Demo Source");
        assert_eq!(descriptor.contract_version(), DATA_ADAPTER_CONTRACT_VERSION);
        assert!(descriptor.capabilities().supports_history());
        assert!(!descriptor.capabilities().supports_forming_updates());

        assert!(AdapterDescriptor::new("", "Name", capabilities).is_err());
        assert!(AdapterDescriptor::new("Bad_ID", "Name", capabilities).is_err());
        assert!(AdapterDescriptor::new("valid", "  ", capabilities).is_err());
    }

    #[test]
    fn fetch_request_defaults_and_cutoff() {
        let series = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series");
        let request = FetchRequest::new(series.clone(), 10);
        assert_eq!(request.series(), &series);
        assert_eq!(request.limit(), 10);
        assert_eq!(request.end_time(), None);

        let request = request.with_end_time(1_000);
        assert_eq!(request.end_time(), Some(1_000));
    }
}
