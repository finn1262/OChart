//! Runs the example CSV adapter against its embedded fixture and prints the latest bars as CSV.
//!
//! `cargo run -p example-adapter` prints eight closed 1m bars for the demo series `CSV:DEMOUSD`.
//! `cargo run -p example-adapter -- 5m 4` prints four aggregated 5m bars (the verbosity of this
//! tiny demo is intentional: it shows the adapter working through the public SDK contract).

#![forbid(unsafe_code)]

use example_adapter::{CsvAdapter, FIXTURE_SYMBOL, FIXTURE_VENUE};
use ochart_core::{BarUpdate, SeriesKey, Timeframe};
use ochart_sdk::{BarSink, DataAdapter, FetchRequest};

struct PrintSink {
    rows: usize,
}

impl BarSink for PrintSink {
    fn on_update(&mut self, update: BarUpdate) {
        match update {
            BarUpdate::Closed(_, bar) => {
                self.rows += 1;
                println!(
                    "{},{:.2},{:.2},{:.2},{:.2},{:.2}",
                    bar.time(),
                    bar.open(),
                    bar.high(),
                    bar.low(),
                    bar.close(),
                    bar.volume()
                );
            }
            BarUpdate::Forming(_, bar) => {
                self.rows += 1;
                println!("# forming bar at {}: close {:.2}", bar.time(), bar.close());
            }
        }
    }
}

fn main() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let timeframe = match arguments.first() {
        Some(code) => code
            .parse::<Timeframe>()
            .map_err(|error| format!("invalid timeframe '{code}': {error}"))?,
        None => Timeframe::M1,
    };
    let limit = match arguments.get(1) {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| format!("invalid bar limit '{raw}'"))?,
        None => 8,
    };

    let adapter = CsvAdapter::from_embedded().map_err(|error| error.to_string())?;
    let descriptor = adapter.descriptor();
    println!(
        "# adapter={} contract_version={} history={} forming_updates={}",
        descriptor.id(),
        descriptor.contract_version(),
        descriptor.capabilities().supports_history(),
        descriptor.capabilities().supports_forming_updates()
    );
    println!(
        "# series={FIXTURE_VENUE}:{FIXTURE_SYMBOL} timeframe={} limit={limit}",
        timeframe.code()
    );
    println!("time,open,high,low,close,volume");

    let series = SeriesKey::new(FIXTURE_VENUE, FIXTURE_SYMBOL, timeframe)
        .map_err(|error| error.to_string())?;
    let mut sink = PrintSink { rows: 0 };
    adapter
        .fetch(&FetchRequest::new(series, limit), &mut sink)
        .map_err(|error| error.to_string())?;
    eprintln!(
        "# printed {} bars from a {}-bar 1m fixture",
        sink.rows,
        adapter.len()
    );
    Ok(())
}
