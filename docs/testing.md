# Testing

Every number in the README comes from a command on this page. All logs are made up.

```console
$ make test           # rules, engine, ledger and the README's demo output
$ make lint           # formatting and lints, for Rust, CloudFormation and Terraform
$ make docs-check     # links, commands and the record format
$ make test-aws       # both deployments, against a local stand-in for AWS
$ make compat         # comparison with sigma-rust on the public rules
```

## What each one shows

### `make test`

Unit tests of the judge, the loader and the worker, and 16 tests of the whole path on real files. They cover the promises in the README:

| Promise | Test |
| --- | --- |
| A repair recovers the alert | `the_demo_recovers_both_alerts` |
| Judging only held events is enough | `a_definite_answer_survives_a_repair`, on 4,000 random cases |
| Each file is recorded once | `eight_workers_judge_each_file_once` |
| A crash loses nothing | `a_worker_that_stops_before_announcing_loses_nothing` |
| Quiet waits for the source's list | `quiet_is_provisional_until_the_source_confirms_it` |
| A lost message is repaired | `a_lost_message_is_repaired_by_the_delivery_list` |
| Silence without logs is blind | `silence_without_logs_is_blind` |
| Old files count as blind for a changed rule | `a_changed_rule_is_blind_on_old_files_and_a_new_title_is_not_a_change` |
| Tampering shows | `an_edited_or_removed_record_shows`, `a_changed_log_is_refused` |
| Text from the caller stays out | `alerts_do_not_carry_text_from_the_caller` |
| The README is true | `the_readme_shows_the_real_demo` |

### `make compat`

Compares the judge with [sigma-rust](https://github.com/jopohl/sigma-rust), a Sigma engine by other authors, so that we do not mark our own homework. It makes 200 events for each public rule, aimed at the edges of that rule, and compares the answers. sigma-rust has no third answer, so this compares the two-answer mode.

Result on December 23, 2026, with SigmaHQ commit `7e5653f`:

| Rules | Files | Compared | Events | Different |
| --- | --- | --- | --- | --- |
| `rules/cloud/aws/cloudtrail` | 58 | 58 | 11,600 | 0 |
| `rules`, which includes the line above | 3,163 | 2,979 | 595,800 | 3 events, in 2 rules |
| `rules-emerging-threats` | 475 | 440 | 88,000 | 0 |
| `rules-threat-hunting` | 141 | 138 | 27,600 | 0 |

- **The three events** have a text such as `middq`, tested with "ends with `D?`". It does end with a `d` and one more letter, so the rule should match. sigma-rust says it does not.
- **One known difference is set aside.** `errorCode: null` matches here when the key is absent, and sigma-rust wants an explicit null. CloudTrail leaves the key out of successful calls, and five public CloudTrail rules rely on that.
- **It found a fault in our loader.** YAML turned the value `00050429` into a number and dropped the zeros. That is fixed, and has a test.
- 207 of the 3,779 rule files use something we do not support, and are refused with a reason. sigma-rust could not load 15 others.

### `make test-aws`

Deploys the CloudFormation template or the Terraform modules to [moto](https://github.com/getmoto/moto), a local stand-in for AWS. Then it puts the demo's files in the log bucket and checks that:

- each file reaches the queue through the EventBridge rule that was deployed
- the worker judges each file once, holds 33 events, and notices the file that never arrived
- a repeated message adds nothing, and a message about another bucket is refused
- after the repair, 33 held events become one late alert with its original time
- a create-only write to an existing record is refused
- `gauge verify` finds no problems
- with other choices (an existing bucket, a KMS key, a locked ledger), the template still deploys
- a second `terraform plan` wants no changes

With `--image`, the worker runs in the base image that AWS publishes for Lambda, behind AWS's own emulator. That has passed for both the ARM and the x86 build.

## What has not been tested

- **A real AWS account.** Nothing here has made a call to AWS.
- **Permissions.** The stand-in does not enforce IAM. It also applies bucket policies without reading their conditions, so the test takes them off after checking that they are there. The create-only policy follows [AWS's own example](https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes-enforce.html).
- **Five resource types in CloudFormation.** moto's CloudFormation has no bucket policies, queue policies, topic policies, trails or alarms. The test adds each with the matching AWS call and the properties the template works out to. `cfn-lint` checks them against AWS's schemas.
- **Real logs.** Real CloudTrail is larger and stranger than the demo. Expect surprises in the expect file.
- **Real digests.** The reader follows the documented format, and a test uses the sample from AWS's documentation.
- **Load.** The largest run was 342,720 events on one machine.
