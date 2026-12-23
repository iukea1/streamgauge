# Architecture

## The path of one file

```mermaid
flowchart LR
    S[CloudTrail] -->|log file| B[(Log bucket)]
    S -->|hourly digest| B
    B -->|new object| W[Worker]
    W -->|judge| J{Every rule:<br/>yes, no, unknown}
    J --> C[(Ledger bucket)]
    C --> A[gauge ask]
    C -->|alerts/| M[Messages]
    R[Repair in sources/] --> X[gauge rejudge]
    C -->|held events| X
    X -->|next attempt| C
```

1. **Land.** The source writes a file. Any tool that can write to a bucket will do.
2. **Judge.** A worker reads the whole file, undoes gzip, and asks every rule about every event.
3. **Record.** The worker creates one object with everything it found.
4. **Announce.** It then creates one small object for each alert, which is what triggers messages.
5. **Compare.** When a digest lands, the worker checks that each file it names has been judged. If one is in the bucket but was never judged, because its message got lost, the worker judges it now. If it is not in the bucket, it counts as missing.
6. **Answer.** `gauge ask` reads the records and the digests for a period, and works out a state.

## Exactly once, without coordination

A file's record has a name that depends only on the file's path:

```text
commits/cloudtrail/2026-12-14/<hash of the path>/000000.json
```

Every worker computes the same name, and the write says "create this only if it does not exist". Storage lets one worker win. The others drop their copy.

What if a worker stops halfway?

| It stops | What happens next |
| --- | --- |
| before the record is written | the queue delivers the message again, and another worker does the work |
| after the record, before the alerts | the next delivery finds the record and creates any alert object that is missing |
| after the alerts, before the message is deleted | the next delivery finds everything in place and changes nothing |

Two objects are never updated together, so there is no moment when the ledger is half right.

The same event can also arrive in two files. An alert's ID comes from the rule and the event's own ID, so that is still one alert.

## Judging again

`gauge rejudge` creates `000001.json` beside `000000.json`. The highest attempt is the current truth about the file, and each attempt is complete by itself. If two people run it at the same time, storage again lets one win.

Before it judges, it checks that the raw file still has the hash that was recorded. If the content has changed, it stops.

## The parts

| Crate | Does | Depends on |
| --- | --- | --- |
| `crates/judge` | reads Sigma rules and answers yes, no or unknown | nothing outside its inputs: no files, no network, no clock |
| `crates/gauge` | storage, records, digests, questions, the demo and the `gauge` command | `judge`, and [`object_store`](https://docs.rs/object_store) for buckets and folders |
| `crates/worker` | turns queue messages into calls to `gauge`, and totals into metrics | `gauge`, and the AWS Lambda runtime |

`gauge` runs the same code on a laptop as the worker runs on AWS. If the worker is down, `gauge run` with the same buckets does its job.

## Speed and memory

Measured on two cores with 2,016 files, 342,720 made-up events (170 MB unzipped) and the 58 public CloudTrail rules:

- about 90,000 events a second in one process, from reading the gzip file to writing the record
- about 22 CPU-seconds for each GB of unzipped logs
- 14 MB of memory at the peak, since one file is held at a time

Rules are looked up by event name and service first, so most rules never run on most events. A larger rule set costs little.

## What it does not do

- **It does not store your logs.** They stay in your bucket. The ledger points at them.
- **It does not search.** Use Athena, or a search tool, on the raw logs.
- **It does not correlate events.** Each rule judges one event at a time. See the [Roadmap](roadmap.md).
- **It is not instant.** An alert follows the file, and CloudTrail takes about five minutes.
