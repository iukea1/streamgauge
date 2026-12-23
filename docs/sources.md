# Sources and expected fields

Two small files tell Streamgauge about a kind of log. One describes how it is written. The other says which fields should be there.

## The source file

[`sources/cloudtrail.yaml`](../sources/cloudtrail.yaml) says how CloudTrail lays out its files and names its fields:

```yaml
name: cloudtrail
product: aws                   # used to pick rules, by their logsource
service: cloudtrail

files: /CloudTrail/            # a log file has this in its path
records: Records               # the list inside each file. Leave out for one JSON record on each line

fields:
  kind: eventName              # what happened
  service: eventSource         # which AWS service wrote it
  time: eventTime
  id: eventID
  actor: userIdentity.arn
  address: sourceIPAddress

also_called: {}                # repairs go here

delivery_list:                 # optional
  format: cloudtrail-digest
  files: /CloudTrail-Digest/
  allow_minutes: 30            # how long after an event its file may still arrive
```

### Repair a field

If the source starts to spell a field in a new way, add the new spelling:

```yaml
also_called:
  userAgent: [user_agent]
  userIdentity: [user_identity]   # also covers userIdentity.arn and everything else below it
```

The usual name is tried first, then the others in order. Rules keep the usual name, so you never edit fifty rules for one rename. Then judge the held events again with `gauge rejudge`.

## The expect file

`expect/cloudtrail.yaml` says which fields should be present on each kind of event. You make it from your own logs:

```console
$ gauge --logs s3://my-org-cloudtrail/AWSLogs/111122223333/CloudTrail/us-east-1/2026/12/13 learn
8160 events, 12 kinds of event. Wrote ./expect/cloudtrail.yaml
```

Choose a period when nothing was wrong. A full working day is a good start. A field counts as expected when it was there in at least 99.5% of the events that could have had it.

```yaml
covered: [errorCode, eventName, eventSource, userAgent, …]   # fields that were studied
always: [eventName, eventSource, userAgent, …]               # for kinds seen fewer than 50 times
by_kind:
  ConsoleLogin: [additionalEventData.MFAUsed, userAgent, …]
  GetCallerIdentity: [userAgent, …]
sources_seen: [ec2.amazonaws.com, sts.amazonaws.com, …]      # services that have logged
```

**Commit this file and review changes to it as you would a rule.** Removing a field from it means nobody will notice when that field goes missing. If you learn from a day when a field was already broken, the file will say that this is normal.

Run `gauge learn` again when you add a rule that reads a new field, when a new AWS service comes into use, or every few months.

### How sure can it be?

- A kind of event seen fewer than 50 times uses the `always` list. A field that only that rare kind has may go missing unnoticed.
- A field that is there in 90% of healthy events is not expected, so its absence says nothing.
- Without an expect file, every missing field counts as unknown. That is safe, and noisy.

## Add another kind of log

Any log works if it lands as files of JSON records, with one field that names the kind of event and one that names the service. Copy `sources/cloudtrail.yaml`, change it, put rules with a matching `logsource` in `rules/`, and pass `--source <name>`.

Without `delivery_list`, quiet answers stay provisional, because nothing can confirm that every file arrived. CloudTrail digests are the only format so far. [Roadmap](roadmap.md) lists what other sources offer.
