# Rules

Rules are [Sigma](https://sigmahq.io) files. The name of the file is the name of the rule, so `rules/cloudtrail/bucket-deleted.yml` is `bucket-deleted` everywhere.

```yaml
title: S3 bucket deleted
level: high
logsource:
  product: aws
  service: cloudtrail
detection:
  call:
    eventSource: s3.amazonaws.com
    eventName: DeleteBucket
  worked:
    errorCode: null
  condition: call and worked
```

A rule is used when its `logsource` has the product and service of the [source](sources.md).

## Write rules that can go blind out loud

1. **Always name the service** with `eventSource`. Without it, nobody can tell when that service stops logging. `gauge check` points out rules that leave it out.
2. **Run `gauge learn` after you use a new field.** Until then, a missing value of that field always counts as unknown.
3. **Then run `gauge check`.** It fails if a rule did not load, or if it has any other advice.

## Use the public rules

```console
$ git clone --depth 1 https://github.com/SigmaHQ/sigma
$ gauge --rules sigma/rules/cloud/aws/cloudtrail check
58 rules loaded, 0 for other logs, 0 not loaded
```

Try these on your own logs before you page anyone. In our tests, `aws_sts_assumerole_misuse` matched every session of an assumed role. And `aws_delete_saml_provider` needs a field called `status`, which AWS does not document for CloudTrail, so on raw logs it should never match.

## What is supported

| Sigma feature | Supported |
| --- | --- |
| Lists, maps and lists of maps | yes |
| `*` and `?` in values, and `\` to escape them | yes |
| `contains`, `startswith`, `endswith`, `all`, `cased`, `exists` | yes |
| `re`, with `i`, `m` and `s` | yes, without look-around |
| `cidr`, `lt`, `lte`, `gt`, `gte`, `fieldref` | yes |
| `null` | yes. It also matches a field that is absent and not expected |
| `and`, `or`, `not`, brackets, `1 of`, `all of`, `them` | yes |
| Bare keywords with no field | no |
| `windash`, `base64`, `base64offset`, `wide`, `expand` | no |
| Counting, `timeframe`, correlation rules | no |

Anything unsupported is refused with a reason. Nothing is skipped in silence:

```text
not loaded: rules/x.yml: modifier `windash` on `CommandLine` is not supported
```

Put numbers such as `0x1410` or `1.10` in quotes. YAML would turn them into 5136 and 1.1, which never appear in the log, so the loader refuses them.

## After you change a rule

A new or changed rule applies to files that land from now on. For older files, `gauge ask` says it is blind there, because those files were judged before the rule existed or by an older version of it. Changing only the title or description does not count. To take a rule back over old logs:

```console
$ gauge … rejudge --from 2026-12-01 --everything
```

Alerts that were already recorded stay, even if the changed rule would now say no.
