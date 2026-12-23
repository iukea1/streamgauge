# Operating

Start with the question, not the dashboard:

```console
$ gauge ask --from 2026-12-14
bucket-deleted              fired     1 alert    every file arrived
key-scanner-used            blind     0 alerts   33 events without userAgent, which should be there
trail-stopped               quiet     0 alerts   every file arrived
```

## Alarms, and what to do

| Alarm | It means | Do this |
| --- | --- | --- |
| **events held** | a field is missing, so some rules could not judge some events | [Repair a field](#repair-a-field) |
| **files missing** | CloudTrail lists a file that is not in the bucket | [Find a missing file](#find-a-missing-file) |
| **files unreadable** | a file is damaged or is not JSON | look at `unreadable` in its record. If a good copy arrives under the same name, run `gauge rejudge` |
| **silence** | no digest for three hours | check that the trail is logging, that validation is on, and that EventBridge is on for the bucket |
| **failed messages** | the worker gave up on a message after five tries | read the worker's log for the error, fix it, then send the messages back to the queue |

```mermaid
flowchart LR
    A[Alarm] --> B{gauge ask}
    B -->|events without a field| C[Repair the field<br/>in sources/]
    B -->|file never received| D[Find the file]
    B -->|judged before this rule| E[rejudge --everything]
    C --> F[Build and deploy] --> G[gauge rejudge]
    D --> H[Put it in the bucket<br/>under its own name] --> I[It is judged<br/>like any other]
    G --> J([Late alerts,<br/>with their real time])
    E --> J
    I --> J
```

## Repair a field

1. **See what changed.** `gauge ask <rule>` names the field. Open one held record: its commit gives the file and the record's place in it.
2. **Decide which it is.**
   - The field has a new name: add it under `also_called` in `sources/cloudtrail.yaml`.
   - The field is truly gone, and that is fine: run `gauge learn` on recent logs and review the change to the expect file.
   - The log was cut off or changed on the way: fix that, then see [A changed log](#a-changed-log).
3. **Deploy it.** Commit, `make package`, deploy. New files are now judged correctly.
4. **Judge the held events again**, from your machine or on AWS:

   ```console
   $ gauge --logs s3://<logs> --ledger s3://<ledger> rejudge --from 2026-12-14
   looked at 24 files again
   held events: 33 before, 0 now
   late alert: key-scanner-used (critical) at 2026-12-14T03:17:42+00:00
   ```

   ```console
   $ aws lambda invoke --function-name <worker> --cli-binary-format raw-in-base64-out \
       --payload '{"rejudge": {"from": "2026-12-14T00:00:00Z"}}' answer.json
   ```

   The function stops after two minutes. For a long outage, use `gauge`.

Late alerts are sent like any other. Their `event_time` is when it really happened, and `late` is true.

## Find a missing file

`gauge ask <rule> --json` lists the names under `missing_files`. First look whether the file has arrived since. If not, check the bucket's policy, its KMS key and its lifecycle rules around that time.

When the file turns up, it is judged by itself. If its notification was lost too, `gauge run` picks it up.

## A changed log

If a raw file's content no longer matches what was judged, `gauge rejudge` stops and says so. Nobody should change CloudTrail files after delivery. Run `aws cloudtrail validate-logs` to find out whether CloudTrail wrote what you have.

## Add or change a rule

1. Write the rule and run `gauge check`.
2. If it reads a new field, run `gauge learn` and review the change.
3. Build and deploy.
4. To take it back over old logs, run `gauge rejudge --from <time> --everything`. Do this from your machine, because it reads every file again. Watch the number of alerts: each new one sends a message.

## Keep an eye on

- **`gauge verify`**, once a day from a scheduled job in another account. It exits with 1 if a record was edited.
- **Rules that stay `unproven`.** Either the service is not in use here, or its logs never reach you.
- **The expect file.** Learn again every few months, and read the difference before you commit it.
