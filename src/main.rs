use {
    anyhow::{Context, Result},
    clap::Parser,
    cu_diff::{Diff, Harness, Scenario, markdown, text},
    std::{fs, path::PathBuf},
};

/// Explain why two builds of a Solana program cost different compute units.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Program build to compare against (.so)
    before: PathBuf,
    /// Program build to examine (.so)
    after: PathBuf,
    /// JSON file with the accounts and instructions to run
    #[arg(short, long)]
    scenario: PathBuf,
    /// Run only the case with this name
    #[arg(short, long)]
    case: Option<String>,
    /// Also write the full report, with call trees, to this Markdown file
    #[arg(short, long, value_name = "FILE")]
    markdown: Option<PathBuf>,
    /// Number of changed frames to print for each case
    #[arg(short, long, default_value_t = 10)]
    limit: usize,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let mut scenario = Scenario::load(&args.scenario)?;
    if let Some(name) = &args.case {
        scenario.select(name)?;
    }
    let before = Harness::new(&scenario, &args.before)?;
    let after = Harness::new(&scenario, &args.after)?;

    let mut cases = Vec::new();
    for case in &scenario.cases {
        let run = |harness: &Harness| {
            harness
                .run(case)
                .with_context(|| format!("case {:?}", case.name))
        };
        let (before, after) = (run(&before)?, run(&after)?);
        let diff = Diff::new(&before, &after);
        println!("{}", text(&case.name, &before, &after, &diff, args.limit));
        cases.push((case.name.as_str(), before, after, diff));
    }
    if let Some(path) = &args.markdown {
        fs::write(path, markdown(&cases))
            .with_context(|| format!("cannot write {}", path.display()))?;
        println!("wrote {}", path.display());
    }
    Ok(())
}
