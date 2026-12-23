# Security

## What it protects against, and what it does not

| Threat | What helps | What is left |
| --- | --- | --- |
| A log format change hides an attack | unknown answers, held events, an alarm | a field that was never common enough to be expected |
| A log file is lost or withheld | the source's own list | up to about an hour and a half before you know |
| An attacker stops the trail | the `trail-stopped` rule, then the *silence* alarm | an attacker who also controls the alarms |
| Someone edits or deletes a result | create-only writes, a policy that denies deletes, hash chains, an optional lock | an administrator who first changes the bucket policy, unless the lock is on |
| Someone changes raw logs | hashes are compared with the digest | Streamgauge does not check the digest's signature. `aws cloudtrail validate-logs` does |
| An attacker writes instructions for an AI agent into a log | alerts leave out text that the caller wrote | the session name in `actor`. See [Letting an AI agent ask](ai-access.md) |

It is not a replacement for access control, or for a control that blocks. It reads logs after the fact.

## Permissions

**The worker** may read objects in the log bucket, list both buckets, read and create objects in the ledger, take messages from its own queue, and write its own logs. It has no permission to delete anything in a bucket, and none to change a bucket, a rule or the trail.

It may list the log bucket for a reason: without that permission, S3 answers "forbidden" for a file that does not exist. A missing log file could then not be told from a permission problem.

**The ledger's bucket policy** applies to everyone, administrators included:

- it denies a `PutObject` without `If-None-Match`, so nothing can be overwritten
- it denies `DeleteObject` and `DeleteObjectVersion`
- it denies connections without TLS

An administrator can still change the policy itself. To close that gap, set `LedgerLockDays` (`ledger_lock_days`). S3 then refuses to delete a record until the time is up, except for someone with `s3:BypassGovernanceRetention`.

**Readers** get `s3:GetObject` and `s3:ListBucket` on the ledger only.

## Data

- **Ledger:** event times, event names, services, the actor's ARN, the source IP address and file paths. Treat it like your CloudTrail logs.
- **Messages:** only the bucket, the rule's name, the day and the alert's ID.
- **Worker logs:** counts, errors and file paths. No event content.

Nothing is sent outside your account. There is no telemetry.

## What a scanner will say

Checkov and similar tools will suggest more than the templates do. These are choices, not oversights:

| Suggestion | Why it is not on |
| --- | --- |
| Customer-managed KMS keys for buckets, queue, topic and logs | everything but the topic is encrypted with AWS-managed keys. A key of your own adds cost, and one more thing that can cut off the logs. The topic carries no event content |
| Access logging on the buckets | turn it on if you have a place for those logs. CloudTrail data events are an alternative |
| Lifecycle rules | how long to keep logs and results is your decision |
| Lambda inside a VPC, code signing, tracing | the worker talks only to S3. Add them if your rules ask for it |
| A dead-letter queue on the function | failed messages go to the dead-letter queue of the SQS queue, which is where they belong for this kind of trigger |

## Reporting a problem

See [SECURITY.md](../SECURITY.md).
