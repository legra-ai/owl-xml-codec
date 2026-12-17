use std::{fs::File, io::Write as _, path::PathBuf};

use crate::measure::Measurement;

/// The optional TSV file named by `BENCH_RESULTS`.
pub struct ResultsFile {
    file: Option<(PathBuf, File)>,
}

impl ResultsFile {
    const HEADER: &str = "operation\tsubject\tside\tnanos\tpeak_bytes";

    pub fn from_env() -> Self {
        let file = std::env::var_os("BENCH_RESULTS")
            .map(PathBuf::from)
            .map(|path| {
                let mut file = File::create(&path)
                    .unwrap_or_else(|error| panic!("cannot create {}: {error}", path.display()));
                writeln!(file, "{}", Self::HEADER).expect("results header writes");
                (path, file)
            });
        Self { file }
    }

    pub fn record(&mut self, measurement: &Measurement) {
        if let Some((path, file)) = &mut self.file {
            writeln!(file, "{}", measurement.tsv_row())
                .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
        }
    }

    pub fn finish(self) {
        if let Some((path, file)) = self.file {
            file.sync_all()
                .unwrap_or_else(|error| panic!("cannot flush {}: {error}", path.display()));
        }
    }
}
