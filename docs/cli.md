# Commands

```text
gauge [--config <folder>] [--rules <folder>] [--source <name>] [--logs <place>] [--ledger <place>] <command>
```

A place is a folder or `s3://bucket/prefix`. For S3, `gauge` reads the usual `AWS_*` environment variables, or the role of the machine it runs on. It does not read `~/.aws` profiles. To use one:

```console
$ eval "$(aws configure export-credentials --profile my-profile --format env)"
$ export AWS_REGION=us-east-1
```

| Option | Environment | Default | Means |
| --- | --- | --- | --- |
| `--config` | `GAUGE_CONFIG` | `.` | folder with `rules/`, `sources/` and `expect/` |
| `--rules` | `GAUGE_RULES` | `<config>/rules` | another folder of Sigma rules |
| `--source` | `GAUGE_SOURCE` | `cloudtrail` | which file in `sources/` describes the logs |
| `--logs` | `GAUGE_LOGS` | none | where the logs are. Never written to |
| `--ledger` | `GAUGE_LEDGER` | none | where results are kept. Only ever added to |

## `gauge demo [--dir gauge-demo]`

Breaks a field, misses an alert, repairs the field and gets the alert back. It leaves its files in the folder, so you can look around and try the other commands on them.

## `gauge check`

Loads the rules and points out anything that would leave them blind: rules that did not load, rules that name no service, and fields that nobody has studied. Use it in a pull request check.

## `gauge learn [--print]`

Studies the logs in `--logs` and writes `expect/<source>.yaml`. With `--print` it prints the result and writes nothing.

## `gauge run`

Judges every log file that has not been judged, then reads the delivery lists. It is safe to run twice, or in two places at once. The AWS worker does the same thing one file at a time.

## `gauge rejudge [--from <time>] [--everything]`

Judges held events again, after a repair. With `--everything` it judges every event again, which is how a new or changed rule reaches old logs.

## `gauge ask [<rule>] [--from <time>] [--to <time>] [--json]`

Says whether a rule fired, and what kind of zero a zero is. Without a rule it answers for all of them. It needs only `--ledger` and `--config`, so a person or agent who asks questions needs no access to the logs.

## `gauge verify`

Recomputes every hash in the ledger and follows every chain.

## Times and exit codes

Times are UTC: `2026-12-14`, `2026-12-14T03:00Z` or `2026-12-14T03:00:00Z`. `--from` defaults to 24 hours ago, and `--to` to now.

| Exit code | Means |
| --- | --- |
| 0 | the command worked |
| 1 | `check` has advice, or `verify` found a problem |
| 2 | the command failed. The reason is on standard error |

`gauge ask` exits with 0 whatever the state is. Read `state` in the JSON.
