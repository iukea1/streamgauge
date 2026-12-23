use anyhow::{Context, Result, bail};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use clap::{Args, Parser, Subcommand};
use gauge::{
    ask::Window,
    config::{Config, expect_file},
    demo,
    engine::Engine,
    learn,
    ledger::Ledger,
    store::Store,
};
use std::{path::PathBuf, process::ExitCode};

/// Security detections that say when they could not see.
#[derive(Parser)]
#[command(name = "gauge", version, about, max_term_width = 100)]
struct Cli {
    #[command(flatten)]
    places: Places,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Places {
    /// Folder that holds rules/, sources/ and expect/
    #[arg(long, global = true, env = "GAUGE_CONFIG", default_value = ".")]
    config: PathBuf,
    /// Another folder of Sigma rules, instead of rules/ in the config folder
    #[arg(long, global = true, env = "GAUGE_RULES")]
    rules: Option<PathBuf>,
    /// Which file in sources/ describes the logs
    #[arg(long, global = true, env = "GAUGE_SOURCE", default_value = "cloudtrail")]
    source: String,
    /// Where the logs are: a folder or s3://bucket/prefix. Never written to
    #[arg(long, global = true, env = "GAUGE_LOGS")]
    logs: Option<String>,
    /// Where results are kept: a folder or s3://bucket/prefix. Only ever added to
    #[arg(long, global = true, env = "GAUGE_LEDGER")]
    ledger: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Break a field, miss an alert, repair the field and get the alert back
    Demo {
        /// Where to put the demo's files
        #[arg(long, default_value = "gauge-demo")]
        dir: PathBuf,
    },
    /// Load the rules and point out anything that would leave them blind
    Check,
    /// Study healthy logs and write down which fields to expect
    Learn {
        /// Print the result instead of writing expect/<source>.yaml
        #[arg(long)]
        print: bool,
    },
    /// Judge every log file that has not been judged, and read the delivery lists
    Run,
    /// Judge held events again, after a repair
    Rejudge {
        #[command(flatten)]
        since: Since,
        /// Judge every event again, so that new and changed rules reach old logs
        #[arg(long)]
        everything: bool,
    },
    /// Ask whether a rule fired. Leave out the rule to ask about all of them
    Ask {
        rule: Option<String>,
        #[command(flatten)]
        since: Since,
        /// End of the period. Default: now
        #[arg(long, value_parser = parse_time)]
        to: Option<DateTime<Utc>>,
        /// Print JSON, for scripts and agents
        #[arg(long)]
        json: bool,
    },
    /// Recompute every hash in the ledger and follow every chain
    Verify,
}

#[derive(Args)]
struct Since {
    /// Start of the period, such as 2026-12-14 or 2026-12-14T03:00Z. Default: 24 hours ago
    #[arg(long, value_parser = parse_time)]
    from: Option<DateTime<Utc>>,
}

impl Since {
    fn time(&self) -> DateTime<Utc> {
        self.from.unwrap_or_else(|| Utc::now() - TimeDelta::hours(24))
    }
}

fn parse_time(text: &str) -> Result<DateTime<Utc>, String> {
    let bare = text.trim_end_matches('Z');
    if let Ok(time) = text.parse() {
        return Ok(time);
    }
    if let Ok(time) = NaiveDateTime::parse_from_str(bare, "%Y-%m-%dT%H:%M") {
        return Ok(time.and_utc());
    }
    match bare.parse::<NaiveDate>() {
        Ok(day) => Ok(day.and_time(chrono::NaiveTime::MIN).and_utc()),
        Err(_) => Err("use a UTC time such as 2026-12-14 or 2026-12-14T03:00Z".into()),
    }
}

impl Places {
    fn load(&self) -> Result<Config> {
        let config = Config::load(&self.config, &self.source, self.rules.as_deref())?;
        for (file, reason) in &config.refused {
            eprintln!("not loaded: {}: {reason}", file.display());
        }
        Ok(config)
    }

    fn logs(&self) -> Result<Store> {
        Store::open(self.logs.as_deref().context("say where the logs are with --logs")?)
    }

    fn ledger(&self) -> Result<Store> {
        Store::open(self.ledger.as_deref().context("say where results are kept with --ledger")?)
    }

    fn engine(&self, config: Config) -> Result<Engine> {
        Engine::open(config, self.logs()?, self.ledger()?)
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("gauge: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// Exit codes: 0 fine, 1 something needs attention, 2 the command failed.
async fn run(cli: Cli) -> Result<ExitCode> {
    let places = &cli.places;
    match cli.command {
        Command::Demo { dir } => {
            demo::run(&dir, &mut std::io::stdout()).await?;
        }
        Command::Check => return check(places),
        Command::Learn { print } => {
            let config = places.load()?;
            let logs = places.logs()?;
            let learned = learn::learn(&config, &logs).await?;
            let yaml = learn::to_yaml(&learned, &logs.name)?;
            if print {
                print!("{yaml}");
            } else {
                let file = expect_file(&places.config, &config.source.name);
                std::fs::create_dir_all(file.parent().context("a folder")?)?;
                std::fs::write(&file, yaml)?;
                println!(
                    "{} events, {} kinds of event. Wrote {}",
                    learned.events,
                    learned.kinds,
                    file.display()
                );
                if !learned.rare.is_empty() {
                    println!(
                        "{} kinds were too rare to study: {}",
                        learned.rare.len(),
                        learned.rare.join(", ")
                    );
                }
            }
        }
        Command::Run => {
            let totals = places.engine(places.load()?)?.run().await?;
            println!("judged {} new files, {} events", totals.files, totals.events);
            println!("{} alerts, {} events held", totals.alerts, totals.held);
            if totals.unreadable > 0 {
                println!("{} files could not be read", totals.unreadable);
            }
            if totals.missing > 0 {
                println!("{} files sent by the source but never received", totals.missing);
            }
        }
        Command::Rejudge { since, everything } => {
            let engine = places.engine(places.load()?)?;
            let done = engine.rejudge(since.time(), everything).await?;
            println!("looked at {} files again", done.files);
            println!("held events: {} before, {} now", done.held_before, done.held_after);
            for alert in &done.new_alerts {
                let time = alert.event_time.map_or("unknown time".into(), |t| t.to_rfc3339());
                println!("late alert: {} ({}) at {time}", alert.rule, alert.level);
            }
        }
        Command::Ask { rule, since, to, json } => {
            let config = places.load()?;
            let seen = config.expect.sources_seen.clone();
            // Asking needs no logs, so a reader does not need access to them.
            let logs = places.logs().or_else(|_| places.ledger())?;
            let engine = Engine::open(config, logs, places.ledger()?)?;
            let window = Window::load(&engine, &seen, since.time(), to.unwrap_or_else(Utc::now)).await?;
            let reports = match &rule {
                Some(rule) => vec![window.report_on(rule)?],
                None => window.report_all(),
            };
            match (json, &rule) {
                (true, Some(_)) => println!("{}", serde_json::to_string_pretty(&reports[0])?),
                (true, None) => println!("{}", serde_json::to_string_pretty(&reports)?),
                (false, _) => {
                    print!("{}", demo::table(&reports, ""));
                    for row in reports.iter().flat_map(|r| &r.rows).filter(|_| rule.is_some()) {
                        let time = row.event_time.map_or("unknown time".into(), |t| t.to_rfc3339());
                        println!(
                            "  {time}  {}  {}",
                            row.actor.as_deref().unwrap_or("?"),
                            row.address.as_deref().unwrap_or("?")
                        );
                    }
                }
            }
        }
        Command::Verify => {
            let checked = Ledger::new(places.ledger()?).verify().await?;
            println!(
                "{} files, {} attempts, {} problems",
                checked.files,
                checked.attempts,
                checked.problems.len()
            );
            for problem in &checked.problems {
                println!("  {problem}");
            }
            if !checked.problems.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn check(places: &Places) -> Result<ExitCode> {
    let config = places.load()?;
    let mut warnings = Vec::new();
    for rule in &config.rules {
        let fields = &config.source.fields;
        if rule.limited_to(&fields.kind).is_some() && rule.limited_to(&fields.service).is_none() {
            warnings.push(format!(
                "{}: names no {}, so nobody can tell if that service goes silent",
                rule.name, fields.service
            ));
        }
        let unstudied: Vec<&str> =
            rule.fields().into_iter().filter(|f| !config.expect.covered.contains(*f)).collect();
        if config.learned && !unstudied.is_empty() {
            warnings.push(format!(
                "{}: nobody has studied {}. Run `gauge learn` again",
                rule.name,
                unstudied.join(", ")
            ));
        }
    }
    if !config.learned {
        warnings.push(
            "no expect file yet, so every missing field counts as unknown. Run `gauge learn` on healthy logs"
                .into(),
        );
    }
    println!(
        "{} rules loaded, {} for other logs, {} not loaded",
        config.rules.len(),
        config.skipped,
        config.refused.len()
    );
    for warning in &warnings {
        println!("  {warning}");
    }
    if !config.refused.is_empty() {
        bail!("some rules were not loaded");
    }
    Ok(if warnings.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
