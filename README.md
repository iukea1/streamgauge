# Streamgauge

**Security detections that tell you when they could not see.**

An open-source detection engine for AWS CloudTrail, built to replace [StreamAlert](https://github.com/airbnb/streamalert). It runs the Sigma rules you already have. When a rule cannot judge an event, it says so, keeps the event, and judges it again after you fix the cause.

<p align="center"><img src="docs/images/missed-alert.svg" alt="A missing field hides an attack from a tool that answers yes or no. Streamgauge says it is blind, holds the event, and recovers the alert after a repair." width="800"></p>

## The problem

**An empty alert list means two different things, and most tools cannot tell you which.** Either nothing happened, or something broke and the rule could no longer see.

Take a rule that catches a stolen AWS key being tested. It looks for the scanner's name in the `userAgent` field. One day the log format changes, and some records spell the field `user_agent`. Nothing crashes, no error appears, and the rule stops working on those records.

We fed that change to StreamAlert 3.5.0's own CloudTrail parser ([script](tools/streamalert_parser_check.py)):

| The record's `userAgent` is | What a StreamAlert rule sees |
| --- | --- |
| there, as usual | `TruffleHog`, so the rule fires |
| missing | an empty text, so the rule says "no match" |
| renamed to `user_agent` | nothing: the record is rejected before any rule runs |

SQL has the same gap. It works out that a comparison with a missing field is *unknown*, and then `WHERE` drops the row as if the answer were *no*.

**It matters more now that AI agents read alerts.** In [one 2026 benchmark](https://arxiv.org/abs/2610.10608), agents that triage alerts were more likely to dismiss a real attack after a search came back empty.

## How Streamgauge fixes it, and why it works this way

| What changes | How | Why |
| --- | --- | --- |
| **Rules have a third answer** | Yes, no or *unknown*. Unknown means a field is missing that should be there. | "I could not check" is the honest answer, and the only one you can act on. |
| **Unknown events are held** | They wait in the record. After a repair, only they are judged again. | An attack hidden by a broken field becomes a late alert instead of no alert. |
| **It asks the source what it sent** | CloudTrail's hourly digest names every file. Streamgauge compares that with what arrived. | One lost file in twelve is an 8% dip in volume. Nobody pages on that. |
| **Every zero has a state** | Quiet, blind or unproven, with a reason. | A person or an agent can tell "nothing happened" from "we could not see". |
| **Storage decides who wins** | Each result is a new object that can be created once and never overwritten. | No database, lock or scheduler to run, and two workers cannot both record a file. |
| **Fewer moving parts** | One queue, one function, one bucket. | StreamAlert's documented path runs through five Lambda functions, a queue and a DynamoDB table. Less to run means less to break quietly. |

[Why we built it this way](docs/why.md) covers the evidence, the costs of each choice, and what we tried and dropped.

## See it happen

You need [Rust](https://rustup.rs) 1.95 or later. No AWS account, no containers.

```console
$ git clone https://github.com/iukea1/streamgauge && cd streamgauge
$ cargo run --release -- demo
```

The first build takes a few minutes, and the demo about a second. It makes a day of made-up CloudTrail logs, breaks a field, and runs the real engine on them:

<!-- demo -->
```text
2  The next day, the source changes its format
   From 03:00, 296 records spell `userAgent` as `user_agent`.
   At 03:17, somebody tests a stolen key with a secret scanner.
   That record is one of the 296.

3  Two kinds of tool judge 12,241 events
   A tool with two answers    0 alerts   looks like a calm day
   Streamgauge                0 alerts   BLIND on 33 events
   …
4  Somebody repairs the field in sources/cloudtrail.yaml
   - also_called: {}
   + also_called:
   +   userAgent: [user_agent]

5  gauge rejudge
   Judged again: the 33 held events, not all 12,241
   LATE ALERT  Secret scanner tested an AWS key
               critical at 03:17:42, from 203.0.113.50
               arn:aws:iam::111122223333:user/old-deploy-key
   Still held: 0
```
<!-- demo -->

296 records changed, but only 33 of them matter to a rule. The other 263 were already a certain "no", whatever their user agent was.

Then the demo loses a whole log file and gets that alert back too. A test keeps this output true to the real thing.

## How it works

<p align="center"><img src="docs/images/how-it-works.svg" alt="Land, judge, record, compare, answer, repair. A repair sends held events back to be judged." width="800"></p>

### Three answers

A rule is a set of checks joined by *and*, *or* and *not*. If one check is unknown, the rule may still be certain: "unknown and no" is no. Only events whose answer really depends on the missing field are held.

<p align="center"><img src="docs/images/three-answers.svg" alt="Two checks say yes and one says unknown. SQL drops the event. Streamgauge holds it." width="800"></p>

A yes or a no never changes when the missing field comes back, which is why judging only the held events is enough. A test checks that property on thousands of random rules. [More on three answers](docs/three-answers.md)

### Four states

`gauge ask` never returns a bare zero. This is how it picks a state:

```mermaid
flowchart TD
    A(["Did this rule fire?"]) --> B["Do any events match?"]
    B -- yes --> F["<b>FIRED</b><br/>rows, with their evidence"]
    B -- no --> C["Are events held, or files missing or unreadable?"]
    C -- yes --> D["<b>BLIND</b><br/>how many, and what to fix"]
    C -- no --> E["Has this service ever logged here?"]
    E -- no --> U["<b>UNPROVEN</b><br/>nobody has shown it can work"]
    E -- yes --> Q["Does the source's own list match what arrived?"]
    Q -- not yet --> P["<b>QUIET, provisional</b><br/>ask again after the next list"]
    Q -- yes --> K["<b>QUIET, confirmed</b><br/>the only safe zero"]

    classDef red fill:#ff7d5e,stroke:#a33a22,color:#2a0d06
    classDef amber fill:#ffcb3d,stroke:#8a6500,color:#2a1f00
    classDef green fill:#45c4b1,stroke:#1c6b60,color:#04211d
    classDef grey fill:#c3d0d3,stroke:#5d7b82,color:#0f2227
    class F red
    class D amber
    class K green
    class U,P grey
```

### Did every file arrive?

<p align="center"><img src="docs/images/delivery-list.svg" alt="CloudTrail's hourly digest names twelve files. Eleven arrived, so the rule is blind, not quiet." width="800"></p>

### Two workers, one record

Workers share nothing and never talk to each other. The bucket settles every race:

```mermaid
sequenceDiagram
    participant Q as Queue
    participant A as Worker A
    participant B as Worker B
    participant L as Ledger bucket
    Q->>A: a file landed
    Q->>B: the same message, again
    A->>A: judge the file
    B->>B: judge the file
    A->>L: create commits/…/000000.json
    L-->>A: created
    B->>L: create commits/…/000000.json
    L-->>B: 412, it already exists
    Note over B: throws its copy away
    A->>L: create alerts/key-scanner-used/…
    Note over L: a new object here sends the message
```

## Run it on AWS

<p align="center"><img src="docs/images/aws.svg" alt="CloudTrail writes to a log bucket. EventBridge puts a message on a queue. A Lambda worker judges the file and adds to a create-only ledger bucket. New alerts and alarms go to an SNS topic." width="800"></p>

Build the worker once, then use whichever tool you prefer. Both create the same thing.

```console
$ cargo install cargo-zigbuild && pip install ziglang     # once
$ make package                                            # dist/streamgauge-worker-arm64.zip
```

**CloudFormation** ([template](deploy/cloudformation/streamgauge.yaml)):

```console
$ aws s3 cp dist/streamgauge-worker-arm64.zip s3://my-code-bucket/streamgauge/0.1.0.zip
$ aws cloudformation deploy --stack-name streamgauge \
    --template-file deploy/cloudformation/streamgauge.yaml \
    --capabilities CAPABILITY_IAM \
    --parameter-overrides \
        CodeBucket=my-code-bucket \
        CodeKey=streamgauge/0.1.0.zip \
        AlertEmail=you@example.com
```

**Terraform** ([modules](deploy/terraform)):

```hcl
module "streamgauge" {
  source = "./deploy/terraform"

  worker_zip      = "dist/streamgauge-worker-arm64.zip"
  log_bucket_name = "my-org-cloudtrail" # leave out to create a new trail
  alert_email     = "you@example.com"
}
```

[Deploying on AWS](docs/deploy-aws.md) covers existing buckets, permissions, updates and removal.

## Use it from an AI agent

```console
$ gauge ask key-scanner-used --from 2026-12-14 --json
```

The answer, shortened:

```json
{
  "state": "blind",
  "rows": [],
  "could_not_judge": 33,
  "why": ["33 events without userAgent, which should be there"],
  "may_close_as_benign": false,
  "next": "repair the field, then run `gauge rejudge`"
}
```

`may_close_as_benign` is true only when the answer is quiet *and* the source's list confirms that every file arrived. Alerts also leave out text that the caller wrote, such as the user agent, because an attacker can put instructions there. [Letting an AI agent ask](docs/ai-access.md)

## What has been tested

| Check | Result |
| --- | --- |
| Compared with [sigma-rust](https://github.com/jopohl/sigma-rust), an engine by other authors, on 3,557 public Sigma rules and 711,400 events | the same answer on all but 3 events, where ours follows the rule |
| Loads the public Sigma rules for CloudTrail | 58 of 58 |
| CloudFormation and Terraform, each deployed to a local AWS stand-in and run end to end | pass |
| The worker in the base image AWS publishes for Lambda, on ARM and x86 | pass |
| Speed: unzip, read, judge and record, 58 rules, one process | about 90,000 events a second |

**Not tested yet:** a real AWS account, real CloudTrail logs, and real digests. The logs in every test are made up, and the stand-in does not enforce IAM. Treat 0.1 as something to try beside what you have, not instead of it. [What was tested, and how](docs/testing.md)

## Find your way around

```text
crates/judge     the three-answer rule engine. No input or output
crates/gauge     storage, held events, delivery lists, and the `gauge` command
crates/worker    the AWS Lambda function
rules/           six starter rules, in Sigma format
sources/         how a log is laid out. This is where you repair a field
expect/          which fields should be there. Written by `gauge learn`
deploy/          CloudFormation template and Terraform modules
spec/            the record format, as a JSON schema
tests/, tools/   the AWS end-to-end test, and the comparisons above
```

| Read this | To |
| --- | --- |
| [Why](docs/why.md) | see the evidence behind each choice, and its cost |
| [Three answers](docs/three-answers.md) | know exactly when an answer is unknown |
| [Architecture](docs/architecture.md) | follow a file through the system |
| [The ledger](docs/ledger.md) | read or check the records yourself |
| [Rules](docs/rules.md) | write rules, or bring public ones |
| [Sources and expected fields](docs/sources.md) | teach it your logs, or add a new kind |
| [Commands](docs/cli.md) | look up `gauge` |
| [Deploying on AWS](docs/deploy-aws.md) | install, update or remove it |
| [Operating](docs/operate.md) | act on an alarm |
| [AI access](docs/ai-access.md) | connect an AI agent safely |
| [Security](docs/security.md) | review permissions and limits |
| [Testing](docs/testing.md) | repeat every number on this page |
| [Moving from StreamAlert](docs/migrate-from-streamalert.md) | run both side by side, then switch |
| [Roadmap](docs/roadmap.md) | see what is missing |

## License

[Apache 2.0](LICENSE). Public Sigma rules are not copied here. They have [their own license](https://github.com/SigmaHQ/Detection-Rule-License). "Streamgauge" is a working title: a stream gauge measures a river, and hydrologists never mistake a dead sensor for a dry riverbed.
