//! Reader and writer throughput and peak heap use against the Rust crates
//! that read and write OWL/XML: horned-owl (`horned_owl::io::owx`).
//!
//! Run with `cargo bench --bench comparison`. `BENCH_CLASSES` sets the size
//! of the generated ontology; without `--bench`, as under `cargo test`, a
//! small corpus runs as a smoke test. `BENCH_SUBJECT=<index>` runs only that
//! subject repeatedly, for a profiler. `BENCH_RESULTS=<path>` also writes
//! the measurements as TSV for `scripts/competitor_watch.py`.

mod corpus;
mod measure;
mod results;
mod subjects;

use measure::{Measurement, PeakAllocator};
use results::ResultsFile;
use subjects::Subject;

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn main() {
    let corpus = corpus::Corpus::from_env();
    println!(
        "corpus: {} classes, {} bytes, {} axioms",
        corpus.classes(),
        corpus.text().len(),
        corpus.axioms()
    );
    if let Some(subject) = Subject::from_env() {
        for _ in 0..10 {
            subject.run(&corpus);
        }
        return;
    }
    let mut results = ResultsFile::from_env();
    println!("{}", Measurement::HEADER);
    for subject in Subject::ALL {
        let measurement = Measurement::take(&ALLOCATOR, subject, &corpus);
        println!("{measurement}");
        results.record(&measurement);
    }
    results.finish();
}
