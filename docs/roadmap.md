# Roadmap

0.1 proves one idea: a field breaks, the tool says so, and the alert comes back. Here is what is missing, in the order we would build it.

## Next: enough for a team

| Feature | Why |
| --- | --- |
| **`gauge plan`** | shows what a rule change would do to months of logs before you merge it |
| **Drills** | runs a real attack in a throwaway account on a schedule. A rule that nothing has tripped lately falls back to `unproven` |
| **Marks for text the caller wrote** | today alerts leave it out. With marks for each field, an agent could ask for it on purpose |
| **A search index** | "have we seen this address in 180 days?" without reading every file |
| **A server for agents** | the same answers as `gauge ask`, without a command line |
| **Digest signatures** | checked here, instead of with a second tool |

## Later, if people ask

- **Counting and correlation**, with ranges for an answer: "four to six failed sign-ins", when two could not be read
- **More sources.** Each needs its own list of what was sent:

  | Source | What it says about itself |
  | --- | --- |
  | VPC Flow Logs | a status on each record: normal, no data or skipped |
  | Windows event logs | a record number that counts up |
  | Kafka | an offset that counts up in each partition |

- **Export to tables** for Athena, DuckDB or Spark
- **Shared results for public rules:** how often each is blind or noisy, with no log content

## Open questions

- **Should the third answer live in [RSigma](https://github.com/timescale/rsigma)?** It already has correlation, backtests and a server for agents. If its maintainers want this, our judge should go away and the rest should build on theirs.
- **Does 99.5% make sense for real logs?** It is a guess that works on made-up ones.
- **Is the name free?** "Streamgauge" has not been checked.

## Not planned

Collecting logs, storing them, a web console, case management, and any language model inside the engine. Good tools do each of those already.
