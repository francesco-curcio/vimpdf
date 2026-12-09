//! Printing through CUPS's `lp`, the same on macOS and Linux. `:print <options>`
//! and the Print window (`crate::ui::print`) both build a `Job`.

use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// `None`: the system's default printer.
    pub printer: Option<String>,
    /// Page ranges as typed ("1-3,7", "%" for the current page); empty for
    /// every page.
    pub pages: String,
    pub copies: u32,
    pub two_sided: bool,
    pub fit: bool,
    /// Other options, `name=value`, passed to `lp -o` as they are.
    pub options: Vec<String>,
}

impl Default for Job {
    fn default() -> Self {
        Job {
            printer: None,
            pages: String::new(),
            copies: 1,
            two_sided: false,
            fit: false,
            options: Vec::new(),
        }
    }
}

pub const MAX_COPIES: u32 = 999;

/// The words `:print` takes, for completion.
const WORDS: &[&str] = &["all", "copies=", "duplex", "fit", "printer=", "simplex"];

/// A character of a page range: a digit, `,`, `-` or `%`.
pub fn is_page_char(c: &str) -> bool {
    c.chars().all(|c| c.is_ascii_digit() || ",-%".contains(c))
}

/// `:print` arguments: page ranges, `copies=N`, `duplex` / `simplex`, `fit`,
/// `printer=NAME`, `all`, and any other `name=value` as an `lp -o` option.
pub fn parse(args: &str) -> Result<Job, String> {
    let mut job = Job::default();
    for word in args.split_whitespace() {
        match word {
            "all" => job.pages.clear(),
            "duplex" | "two-sided" => job.two_sided = true,
            "simplex" | "one-sided" => job.two_sided = false,
            "fit" => job.fit = true,
            w if is_page_char(w) => w.clone_into(&mut job.pages),
            w => match w.split_once('=') {
                Some(("copies", n)) => {
                    job.copies = n
                        .parse()
                        .ok()
                        .filter(|n| (1..=MAX_COPIES).contains(n))
                        .ok_or_else(|| format!("copies= takes 1 to {MAX_COPIES}, got '{n}'"))?;
                }
                Some(("printer", p)) if !p.is_empty() => job.printer = Some(p.to_owned()),
                Some((name, _)) if !name.is_empty() => job.options.push(w.to_owned()),
                _ => {
                    return Err(format!(
                        "'{w}' is not a page range or print option \
                         (copies=N, duplex, fit, printer=NAME, name=value)"
                    ));
                }
            },
        }
    }
    Ok(job)
}

/// Check page ranges against the document and spell them for CUPS: `%` is
/// `current` (1-based), open ends ("5-", "-3") run to the last / first page.
pub fn page_ranges(spec: &str, current: usize, count: usize) -> Result<String, String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(String::new());
    }
    let page = |s: &str, missing: usize| -> Result<usize, String> {
        let n = match s.trim() {
            "" => missing,
            "%" => current,
            s => s
                .parse()
                .map_err(|_| format!("'{s}' is not a page number"))?,
        };
        if (1..=count).contains(&n) {
            Ok(n)
        } else {
            Err(format!("No page {n}: the document has {count}"))
        }
    };
    let mut parts = Vec::new();
    for part in spec.split(',').filter(|p| !p.trim().is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (page(a, 1)?, page(b, count)?),
            None => {
                let n = page(part, 1)?;
                (n, n)
            }
        };
        if a > b {
            return Err(format!("Pages {a}-{b} run backwards"));
        }
        parts.push(if a == b {
            a.to_string()
        } else {
            format!("{a}-{b}")
        });
    }
    Ok(parts.join(","))
}

/// The arguments to `lp` for `job` (pages already checked by `page_ranges`).
pub fn lp_args(job: &Job, file: &Path, title: &str) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(p) = &job.printer {
        args.extend(["-d".into(), p.clone()]);
    }
    args.extend(["-t".into(), title.to_owned()]);
    args.extend(["-n".into(), job.copies.to_string()]);
    if !job.pages.is_empty() {
        args.extend(["-o".into(), format!("page-ranges={}", job.pages)]);
    }
    // Always said, so a printer that defaults to two-sided follows the window.
    let sides = if job.two_sided {
        "sides=two-sided-long-edge"
    } else {
        "sides=one-sided"
    };
    args.extend(["-o".into(), sides.into()]);
    if job.fit {
        args.extend(["-o".into(), "fit-to-page".into()]);
    }
    for o in &job.options {
        args.extend(["-o".into(), o.clone()]);
    }
    args.extend(["--".into(), file.display().to_string()]);
    args
}

/// Send `file` to the printer. `lp` only hands it to the local print
/// service, so this returns quickly.
pub fn submit(job: &Job, file: &Path, title: &str) -> Result<(), String> {
    // lp itself says only "No such file or directory" for an unknown printer.
    if let Some(p) = &job.printer
        && !printers().contains(p)
    {
        return Err(format!(
            "No printer named {p} (:print printer=<Tab> lists them)"
        ));
    }
    let out = Command::new("lp")
        .args(lp_args(job, file, title))
        .output()
        .map_err(|e| format!("Cannot run lp: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!(
            "Printing failed: {}",
            err.trim().trim_start_matches("lp: ")
        ))
    }
}

/// What was printed, for the status bar.
pub fn summary(job: &Job, default: Option<&str>) -> String {
    let pages = if job.pages.is_empty() {
        "all pages".to_owned()
    } else {
        format!("pages {}", job.pages)
    };
    let mut extras = Vec::new();
    if job.copies > 1 {
        extras.push(format!("{} copies", job.copies));
    }
    if job.two_sided {
        extras.push("two-sided".into());
    }
    let extras = if extras.is_empty() {
        String::new()
    } else {
        format!(" ({})", extras.join(", "))
    };
    let printer = job
        .printer
        .as_deref()
        .or(default)
        .unwrap_or("the default printer");
    format!("Sent {pages}{extras} to {printer}")
}

fn lpstat(arg: &str) -> String {
    Command::new("lpstat")
        .arg(arg)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The printers the system knows (set up or found on the network).
pub fn printers() -> Vec<String> {
    lpstat("-e")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The system's default printer, if one is set.
pub fn default_printer() -> Option<String> {
    let out = lpstat("-d");
    let name = out.trim().rsplit_once(": ")?.1.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Completions for the last word of `:print`.
pub fn complete(word: &str) -> Vec<String> {
    if let Some(name) = word.strip_prefix("printer=") {
        return printers()
            .into_iter()
            .filter(|p| p.starts_with(name))
            .map(|p| format!("printer={p}"))
            .collect();
    }
    WORDS
        .iter()
        .filter(|w| w.starts_with(word))
        .map(|w| (*w).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_options() {
        let job = parse("3-7,% copies=2 duplex fit printer=Office media=A4").unwrap();
        assert_eq!(
            job,
            Job {
                printer: Some("Office".into()),
                pages: "3-7,%".into(),
                copies: 2,
                two_sided: true,
                fit: true,
                options: vec!["media=A4".into()],
            }
        );
        assert_eq!(parse("").unwrap(), Job::default());
        assert_eq!(parse("5 all").unwrap().pages, "");
        assert!(parse("copies=0").is_err());
        assert!(parse("copies=x").is_err());
        assert!(parse("landscape").is_err());
        assert!(parse("=x").is_err());
    }

    #[test]
    fn checks_and_spells_page_ranges() {
        assert_eq!(page_ranges("", 2, 10), Ok(String::new()));
        assert_eq!(page_ranges("1-3,7", 2, 10), Ok("1-3,7".into()));
        assert_eq!(page_ranges("%", 4, 10), Ok("4".into()));
        assert_eq!(page_ranges("%-", 4, 10), Ok("4-10".into()));
        assert_eq!(page_ranges("-3, 5-5,", 1, 10), Ok("1-3,5".into()));
        assert!(page_ranges("11", 1, 10).is_err());
        assert!(page_ranges("0", 1, 10).is_err());
        assert!(page_ranges("5-2", 1, 10).is_err());
        assert!(page_ranges("1-2-3", 1, 10).is_err());
    }

    #[test]
    fn builds_lp_arguments() {
        let job = Job {
            printer: Some("P".into()),
            pages: "1-2".into(),
            copies: 3,
            two_sided: true,
            fit: true,
            options: vec!["media=A4".into()],
        };
        assert_eq!(
            lp_args(&job, Path::new("/t/a.pdf"), "a.pdf").join(" "),
            "-d P -t a.pdf -n 3 -o page-ranges=1-2 -o sides=two-sided-long-edge \
             -o fit-to-page -o media=A4 -- /t/a.pdf"
        );
        assert_eq!(
            lp_args(&Job::default(), Path::new("a.pdf"), "a").join(" "),
            "-t a -n 1 -o sides=one-sided -- a.pdf"
        );
        assert_eq!(
            summary(&job, None),
            "Sent pages 1-2 (3 copies, two-sided) to P"
        );
        assert_eq!(
            summary(&Job::default(), Some("Home")),
            "Sent all pages to Home"
        );
    }

    #[test]
    fn completes_words() {
        assert_eq!(complete("du"), ["duplex"]);
        assert_eq!(complete("co"), ["copies="]);
    }
}
