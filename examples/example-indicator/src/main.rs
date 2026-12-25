//! Computes the example Rate of Change study over a few synthetic bars and prints the plot.
//!
//! `cargo run -p example-indicator` prints one value per bar for the default settings and for a
//! short lookback, showing `NaN` warmup positions.

#![forbid(unsafe_code)]

use example_indicator::{ExampleRoc, PLOT_ID};
use ochart_core::ClosedBar;
use ochart_sdk::{IndicatorDefinition, InputValue, StudySettings};

fn main() -> Result<(), String> {
    let study = ExampleRoc::new().map_err(|error| error.to_string())?;
    let descriptor = study.descriptor();
    println!(
        "# study={} contract_version={} plots={}",
        descriptor.id(),
        descriptor.contract_version(),
        descriptor.plots().len()
    );

    let closes: [f64; 8] = [10.0, 12.0, 11.0, 15.0, 14.0, 18.0, 17.5, 21.0];
    let mut bars = Vec::new();
    for (index, close) in closes.iter().enumerate() {
        let time = 1_767_225_600_000 + index as i64 * 60_000;
        let open = if index == 0 {
            *close
        } else {
            closes[index - 1]
        };
        let high = open.max(*close) + 0.25;
        let low = open.min(*close) - 0.25;
        let bar = ClosedBar::new(time, open, high, low, *close, 100.0 + index as f64)
            .map_err(|error| error.to_string())?;
        bars.push(bar);
    }

    let settings = StudySettings::from_defaults(descriptor)
        .with_value("period", InputValue::Int(3))
        .with_value("percent", InputValue::Bool(true));
    let output = study
        .compute(&bars, &settings)
        .map_err(|error| error.to_string())?;
    let values = output.plot(PLOT_ID).ok_or("plot missing")?.values();
    println!("bar,time,close,roc_percent");
    for (index, (bar, value)) in bars.iter().zip(values).enumerate() {
        let formatted = if value.is_nan() {
            "NaN".to_owned()
        } else {
            format!("{value:.4}")
        };
        println!("{index},{},{:.2},{formatted}", bar.time(), bar.close());
    }
    Ok(())
}
