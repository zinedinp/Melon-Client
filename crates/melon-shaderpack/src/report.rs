//! Everything that failed loading a pack, at once: each program's
//! failure, and the distinct causes behind them (a missing name every
//! program trips over counts once).

use std::fmt;

/// Where in the load a failure happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// The pack's properties files and program list.
    Read,
    /// Preprocessing and analysing a program's GLSL.
    Translate,
    /// shaderc on the translated GLSL.
    Compile,
}

/// One program's failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The program, or the file read (`shaders/block.properties`).
    pub what: String,
    pub step: Step,
    /// The error with its context, one cause a line.
    pub message: String,
}

impl Failure {
    pub fn new(what: impl Into<String>, step: Step, error: &anyhow::Error) -> Self {
        Self {
            what: what.into(),
            step,
            message: format!("{error:#}"),
        }
    }

    /// Its compiler errors without their place (`'x' : undeclared
    /// identifier`), else its message's last part.
    pub(crate) fn causes(&self) -> Vec<String> {
        let errors: Vec<String> = self
            .message
            .lines()
            .filter_map(|line| {
                line.split_once("error: ")
                    .map(|(_, rest)| rest.trim().to_owned())
            })
            .collect();
        if errors.is_empty() {
            let last = self.message.rsplit(": ").next().unwrap_or(&self.message);
            return vec![last.trim().to_owned()];
        }
        errors
    }
}

/// A pack's failures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub failures: Vec<Failure>,
}

impl Report {
    pub fn push(&mut self, failure: Failure) {
        self.failures.push(failure);
    }

    /// Records `result`'s error, if any, as `what`'s at `step`.
    pub fn check<T>(&mut self, what: &str, step: Step, result: anyhow::Result<T>) -> Option<T> {
        result
            .map_err(|e| self.push(Failure::new(what, step, &e)))
            .ok()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.failures.is_empty()
    }

    /// `Ok(value)` without failures, else the report as the error.
    pub(crate) fn into_result<T>(self, value: impl FnOnce() -> T) -> anyhow::Result<T> {
        if self.is_empty() {
            Ok(value())
        } else {
            Err(self.into())
        }
    }

    /// The distinct causes, most programs first, each with the programs
    /// it fails.
    pub(crate) fn causes(&self) -> Vec<(String, Vec<&str>)> {
        let mut causes: Vec<(String, Vec<&str>)> = Vec::new();
        for failure in &self.failures {
            for cause in failure.causes() {
                match causes.iter_mut().find(|(c, _)| *c == cause) {
                    Some((_, programs)) => {
                        if !programs.contains(&failure.what.as_str()) {
                            programs.push(&failure.what);
                        }
                    }
                    None => causes.push((cause, vec![&failure.what])),
                }
            }
        }
        causes.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        causes
    }
}

impl fmt::Display for Report {
    /// The causes, then each failure in full.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let causes = self.causes();
        writeln!(
            f,
            "{} programs failed, {} causes:",
            self.failures.len(),
            causes.len()
        )?;
        for (cause, programs) in &causes {
            let more = programs.len().saturating_sub(3);
            let first: Vec<&str> = programs.iter().take(3).copied().collect();
            write!(f, "- {cause} ({}", first.join(", "))?;
            if more > 0 {
                write!(f, " and {more} more")?;
            }
            writeln!(f, ")")?;
        }
        for failure in &self.failures {
            writeln!(
                f,
                "\n{} ({:?}):\n{}",
                failure.what, failure.step, failure.message
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for Report {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_count_once_across_programs() {
        let mut report = Report::default();
        let error = |text: &str| anyhow::anyhow!("{text}");
        report.push(Failure::new(
            "gbuffers_line",
            Step::Compile,
            &error("2 compilation errors:\na.glsl:3: error: 'vaPosition' : undeclared identifier\na.glsl:4: error: 'x' : bad"),
        ));
        report.push(Failure::new(
            "gbuffers_basic",
            Step::Compile,
            &error("1 compilation error:\nb.glsl:9: error: 'vaPosition' : undeclared identifier"),
        ));
        report.push(Failure::new(
            "shaders/block.properties",
            Step::Read,
            &error("#if without #endif"),
        ));
        let causes = report.causes();
        assert_eq!(causes[0].0, "'vaPosition' : undeclared identifier");
        assert_eq!(causes[0].1, ["gbuffers_line", "gbuffers_basic"]);
        assert_eq!(causes.len(), 3);
        assert!(
            report
                .to_string()
                .starts_with("3 programs failed, 3 causes:")
        );
        assert!(Report::default().into_result(|| 1).is_ok());
    }
}
