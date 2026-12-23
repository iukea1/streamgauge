# The ledger

The ledger is a folder or bucket of JSON files. They are created once and never changed, so you can read, copy or check them with any tool.

```text
commits/<source>/<day>/<file id>/<attempt>.json    what one judging of one file found
rulesets/<version>.json                            which rules that version held
deliveries/<source>/<day>/<list id>.json           what the source says it sent
alerts/<rule>/<day>/<alert id>.json                a copy of each alert, to trigger messages
```

`<day>` comes from the file's name. `<file id>` is the start of the SHA-256 of its path.

## A commit

This is the record of the file with the hidden attack, from `gauge demo`, before the repair. The [JSON schema](../spec/commit.schema.json) describes every field, and a test checks the demo's records against it.

```json
{
  "format": "streamgauge.commit/1",
  "source": "cloudtrail",
  "file": {
    "key": "AWSLogs/111122223333/CloudTrail/us-east-1/2026/12/14/…_20261214T0315Z_….json.gz",
    "sha256": "…",
    "events": 171,
    "first": "2026-12-14T03:15:01Z",
    "last": "2026-12-14T03:19:56Z"
  },
  "attempt": 0,
  "judged_at": "…",
  "versions": { "rules": "…", "source": "…", "expect": "…" },
  "receipts": [
    {
      "rule": "key-scanner-used",
      "state": "blind",
      "yes": 0,
      "unknown": 1,
      "why": { "userAgent": 1 }
    }
  ],
  "alerts": [],
  "held": [
    {
      "record": 95,
      "event_time": "2026-12-14T03:17:42Z",
      "rules": ["key-scanner-used"],
      "missing": ["userAgent"]
    }
  ],
  "prev": "0000…",
  "hash": "…"
}
```

- **`receipts`** lists the rules that fired or could not judge something. Every other rule in the ruleset judged all the events and found nothing.
- **`versions`** are short hashes of the rules, the source file and the expect file that decided the answers.
- **`held`** says where each waiting event is, so that it can be read from the raw file again.
- **`unreadable`** appears when the file could not be read at all. Every rule is then blind on it.

## The four states

| State | Means | Safe to close a case on? |
| --- | --- | --- |
| `fired` | at least one event matched | no |
| `blind` | events are held, files are missing or unreadable, or nothing was judged | no |
| `unproven` | the rule's service has never logged here, so nobody has shown that the rule can see anything | no |
| `quiet` | nothing matched, and the rule could have seen it | only when `confirmed` is true |

`confirmed` needs three things: digests that cover the whole period and 30 minutes more, every file on them judged, and every hash the same. CloudTrail sometimes sends a *backfill* digest later that names a file it forgot. If that file is missing, a confirmed answer turns blind again.

## Checking it

```console
$ gauge --ledger <place> verify
84 files, 108 attempts, 0 problems
```

Each attempt holds the hash of the one before it. `verify` recomputes every hash and follows every chain, so it notices an attempt that was edited, or removed from the middle.

It cannot notice that a file's *last* attempt was removed, or all of them. That is what the bucket is for: on AWS the ledger's policy denies overwriting and deleting, and you can add an S3 Object Lock. See [Security](security.md).

## Reading it from somewhere else

To load alerts into another tool, watch for new objects below `alerts/`. To build a table, read the highest attempt of each file below `commits/`.

`streamgauge.commit/1` will not change its meaning. A change that would break a reader gets a new number.
