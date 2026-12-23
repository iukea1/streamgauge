# Moving from StreamAlert

Run both for a while and compare. Do not switch on a promise.

## What maps to what

| StreamAlert | Streamgauge |
| --- | --- |
| A Python rule | a [Sigma rule](rules.md) |
| `conf/schemas/*.json` | [`sources/*.yaml`](sources.md), plus an expect file it learns |
| Classifier, rules engine, alert merger, alert processor | one worker |
| Alerts table in DynamoDB | the [ledger](ledger.md) |
| Outputs such as Slack or PagerDuty | an SNS topic. Point your outputs at it |
| Lookup tables | not supported. Put short lists in the rule |
| Scheduled queries, and rules that count | not supported yet. Keep them where they are. See the [Roadmap](roadmap.md) |
| Rule staging | deploy a second stack with the new rules and no `AlertEmail` |

## Convert a rule

```python
@rule(logs=['cloudtrail:events'])
def bucket_deleted(rec):
    return (
        rec['eventSource'] == 's3.amazonaws.com'
        and rec['eventName'] == 'DeleteBucket'
        and not rec.get('errorCode')
    )
```

becomes

```yaml
title: S3 bucket deleted
level: high
logsource: { product: aws, service: cloudtrail }
detection:
  call:
    eventSource: s3.amazonaws.com
    eventName: DeleteBucket
  worked:
    errorCode: null
  condition: call and worked
```

First check whether [SigmaHQ](https://github.com/SigmaHQ/sigma/tree/master/rules/cloud/aws/cloudtrail) already has the rule. Then sort yours into three piles:

1. **Comparisons on one event.** Convert these.
2. **Comparisons with a list from elsewhere.** Copy the list into the rule if it is short and rarely changes.
3. **Counting, joining or calling out.** Leave these in StreamAlert or in scheduled queries.

## Run both

1. Deploy Streamgauge on the same log bucket. It only reads from it, and StreamAlert does not notice. If StreamAlert uses S3 notifications on that bucket, add the EventBridge setting *beside* them. See [Deploying on AWS](deploy-aws.md#turn-on-eventbridge-for-an-existing-bucket).
2. Judge the last 30 days with `gauge run`, so that there is history to compare.
3. Each week, compare the alerts by event ID. Explain every difference. Expect three kinds:
   - only Streamgauge has it: a record that StreamAlert rejected, or a late alert
   - only StreamAlert has it: a rule in pile 2 or 3, or a mistake in a converted rule
   - neither fired, and Streamgauge says `blind`: that is the case this project is for
4. Switch one rule at a time: point its messages at Streamgauge, and turn it off in StreamAlert.

**Switch when** 30 days have passed with every difference explained, and you have seen it go blind on purpose and recover.

## Going back

StreamAlert keeps running until you turn it off, and Streamgauge never writes to its data. To go back, turn the rules on again.
