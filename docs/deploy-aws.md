# Deploying on AWS

CloudFormation and Terraform create the same system: a queue, a Lambda function, a ledger bucket, a message topic and five alarms. Pick whichever you already use.

**Before you start:** 0.1 has run against a local stand-in for AWS, not yet in a real account. Try it in a test account first.

## 1. Decide where it goes

Deploy in the **account and Region that own the log bucket**. If your organization sends every account's logs to a central logging account, that is the place.

| You have | Do this |
| --- | --- |
| No trail yet, or a test account | leave the log bucket empty. A new trail and bucket are created |
| A CloudTrail bucket | pass its name, and turn on EventBridge notifications first (below) |

Also check that your trail has **log file validation** turned on. That is what writes the hourly digests. Without them, nothing can confirm that every file arrived.

### Turn on EventBridge for an existing bucket

This replaces the bucket's whole notification configuration, so read what is there first and add to it:

```console
$ aws s3api get-bucket-notification-configuration --bucket my-org-cloudtrail > notify.json
$ # add   "EventBridgeConfiguration": {}   to notify.json, and keep everything else
$ aws s3api put-bucket-notification-configuration --bucket my-org-cloudtrail \
    --notification-configuration file://notify.json
```

Neither template does this for you, because it could remove a notification you rely on.

## 2. Build the worker

```console
$ cargo install cargo-zigbuild && pip install ziglang     # once
$ make package
/…/dist/streamgauge-worker-arm64.zip
```

The zip holds the worker and your `rules/`, `sources/` and `expect/`. **To change a rule or repair a field, change the file, build again and deploy again.** That way every change goes through your normal review.

On the first deployment you have no expect file, so every missing field counts as unknown. After a healthy day:

```console
$ gauge --logs s3://<log bucket>/AWSLogs/<account>/CloudTrail/<region>/<year>/<month>/<day> learn
```

Review `expect/cloudtrail.yaml`, commit it, build and deploy.

## 3a. CloudFormation

```console
$ aws s3 cp dist/streamgauge-worker-arm64.zip s3://my-code-bucket/streamgauge/0.1.0.zip
$ aws cloudformation deploy \
    --stack-name streamgauge \
    --template-file deploy/cloudformation/streamgauge.yaml \
    --capabilities CAPABILITY_IAM \
    --parameter-overrides \
        CodeBucket=my-code-bucket \
        CodeKey=streamgauge/0.1.0.zip \
        LogBucketName=my-org-cloudtrail \
        AlertEmail=security@example.com
$ aws cloudformation describe-stacks --stack-name streamgauge --query 'Stacks[0].Outputs'
```

Use a new `CodeKey` for each build. CloudFormation compares the key, not the content.

| Parameter | Default | Means |
| --- | --- | --- |
| `CodeBucket`, `CodeKey` | required | where the zip is |
| `LogBucketName` | empty | your CloudTrail bucket. Empty creates a trail and a bucket |
| `LogKmsKeyArn` | empty | the key that encrypts that bucket |
| `LedgerLockDays` | `0` | days of S3 Object Lock on each record. Decide before the first deployment |
| `AlertEmail` | empty | address for alerts and alarms |
| `Architecture` | `arm64` | must match the zip |
| `MemorySize` | `512` | megabytes for the worker |
| `MaxConcurrency` | `10` | most workers at once |
| `LogRetentionDays` | `30` | days to keep the worker's own logs |

## 3b. Terraform

Call the root module from your own configuration, or start from an [example](../deploy/terraform/examples):

```hcl
module "streamgauge" {
  source = "github.com/iukea1/streamgauge//deploy/terraform"

  worker_zip       = "${path.root}/streamgauge-worker-arm64.zip"
  log_bucket_name  = "my-org-cloudtrail"
  ledger_lock_days = 365
  alert_email      = "security@example.com"
}
```

The variables match the parameters above: `name`, `worker_zip`, `log_bucket_name`, `log_kms_key_arn`, `ledger_lock_days`, `alert_email`, `architecture`, `memory_size`, `max_concurrency` and `log_retention_days`. There is one more, `force_destroy`, for test accounts.

| Module | Creates |
| --- | --- |
| [`modules/cloudtrail`](../deploy/terraform/modules/cloudtrail) | a trail and its bucket, only when you give no bucket |
| [`modules/ledger`](../deploy/terraform/modules/ledger) | the append-only bucket, and a read-only policy for people and agents |
| [`modules/worker`](../deploy/terraform/modules/worker) | the queue, the function, its role and the EventBridge rule |
| [`modules/messages`](../deploy/terraform/modules/messages) | the topic and the five alarms |

It needs Terraform 1.9 or later and version 6 of the AWS provider.

## 4. Check that it works

Confirm the subscription in the mail from AWS. Within about 15 minutes of activity in the account, files should be judged:

```console
$ export GAUGE_LEDGER=s3://<ledger bucket>
$ gauge ask --from <today>
```

Then break it on purpose. Tools that are never tested fail silently, and this one claims not to:

1. Run `gauge demo`, and copy one of its log files from after 03:00 into a **test** log bucket, under the same path.
2. The *events held* alarm should fire within about five minutes.
3. `gauge ask key-scanner-used --from 2026-12-14` should say `blind`.

## 5. Judge the files that were there before

The queue only hears about new files. To take in older ones, run the same code from your machine:

```console
$ gauge --logs s3://my-org-cloudtrail/AWSLogs/<account>/CloudTrail/<region>/2026/12 \
        --ledger s3://<ledger bucket> run
```

## What you pay for

Nothing runs when nothing lands. The bill comes from Lambda time, S3 requests, a little storage, and CloudWatch alarms and metrics. The worker used about 22 CPU-seconds for each GB of unzipped logs in our test. One log file costs about three S3 reads or lists and one or two writes, plus one write for each alert.

Many small files cost more than a few big ones, so requests may matter more than computing. Check with your own file count.

## Updating and removing

**Update:** build, then deploy again. Workers finish the file they are on. Records from before keep the versions of the rules that judged them.

**Remove:** deleting the CloudFormation stack keeps both buckets. `terraform destroy` stops at a bucket that is not empty, unless you set `force_destroy`. The ledger's policy denies deletes, so to empty it yourself you first have to remove that policy.

## How the templates are checked

- `cfn-lint` on the template, with no findings.
- `terraform validate`, `terraform fmt` and `terraform test`.
- Each one deployed to a [local stand-in for AWS](https://github.com/getmoto/moto). Then real files go through the bucket, EventBridge and queue that it created, to the real worker.
- A second `terraform plan`, which wants no changes.

The stand-in does not enforce IAM or bucket policies, and its CloudFormation lacks five resource types that the test adds by hand. So the permissions have been read closely but not proven. [Testing](testing.md) has the details.
