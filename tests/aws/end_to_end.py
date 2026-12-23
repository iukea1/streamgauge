"""Deploys Streamgauge to a local stand-in for AWS and runs the whole path.

    python tests/aws/end_to_end.py cloudformation
    python tests/aws/end_to_end.py terraform
    python tests/aws/end_to_end.py cloudformation --image [--arch arm64]

What is real here: the template or modules, the wiring they create (bucket to EventBridge to queue),
the worker binary, and the settings the deployment gives it. What is not: AWS itself. The stand-in
(moto) does not enforce IAM or bucket policies, and this script plays the part of the Lambda service.
With --image, the worker runs in the base image that AWS publishes for Lambda, which needs Docker.
"""

import argparse
import http.server
import json
import logging
import os
import pathlib
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

import boto3
from moto.core.common_models import CloudFormationModel
from moto.s3.models import FakeBucket
from moto.server import ThreadedMotoServer

REPO = pathlib.Path(__file__).resolve().parents[2]
REGION = "us-east-1"
IMAGE = "public.ecr.aws/lambda/provided:al2023"
FROM, TO = "2026-12-14", "2026-12-14T06:00Z"


def say(text):
    print(f"  ok  {text}", flush=True)


def check(condition, text):
    if not condition:
        sys.exit(f"FAILED: {text}")
    say(text)


class Lambda:
    """Plays the Lambda service: starts the worker and hands it one event at a time."""

    def __init__(self, binary, task_root, environment):
        self.events, self.answers = queue.Queue(), queue.Queue()
        service = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                event = service.events.get()
                if event is None:
                    return
                body = json.dumps(event).encode()
                self.send_response(200)
                self.send_header("Lambda-Runtime-Aws-Request-Id", "test")
                self.send_header("Lambda-Runtime-Deadline-Ms", "9999999999999")
                self.send_header("Lambda-Runtime-Invoked-Function-Arn", "arn:aws:lambda:us-east-1:123456789012:function:test")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                service.answers.put((self.path.rsplit("/", 1)[-1], json.loads(body or b"null")))
                self.send_response(202)
                self.send_header("Content-Length", "0")
                self.end_headers()

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.log = tempfile.TemporaryFile("w+")
        self.process = subprocess.Popen(
            [binary],
            stdout=self.log,
            env={
                **environment,
                "LAMBDA_TASK_ROOT": str(task_root),
                "AWS_LAMBDA_RUNTIME_API": f"127.0.0.1:{self.server.server_port}",
                "AWS_LAMBDA_FUNCTION_NAME": "test",
                "AWS_LAMBDA_FUNCTION_MEMORY_SIZE": "512",
                "AWS_LAMBDA_FUNCTION_VERSION": "1",
                "AWS_LAMBDA_LOG_STREAM_NAME": "test",
                "AWS_LAMBDA_LOG_GROUP_NAME": "test",
            },
        )

    def invoke(self, event):
        self.events.put(event)
        kind, answer = self.answers.get(timeout=60)
        if kind != "response":
            sys.exit(f"FAILED: the worker answered with an error: {answer}")
        return answer

    def output(self):
        self.log.seek(0)
        return self.log.read().splitlines()

    def stop(self):
        self.process.kill()
        self.process.wait()
        self.server.shutdown()


class LambdaImage:
    """Runs the worker in AWS's own base image, behind AWS's own Lambda emulator."""

    def __init__(self, binary, task_root, environment, arch):
        settings = [f"--env={k}={v}" for k, v in environment.items()]
        platform = {"x86_64": "linux/amd64", "arm64": "linux/arm64"}[arch]
        self.id = subprocess.run(
            ["docker", "run", "--detach", "--network=host", f"--platform={platform}", *settings]
            + [f"--volume={task_root}:/var/task:ro", f"--volume={binary}:/var/runtime/bootstrap:ro", IMAGE, "bootstrap"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def invoke(self, event):
        url = "http://127.0.0.1:8080/2015-03-31/functions/function/invocations"
        for _ in range(60):
            try:
                with urllib.request.urlopen(url, json.dumps(event).encode(), timeout=120) as reply:
                    answer = json.load(reply)
                break
            except (ConnectionError, urllib.error.URLError):
                time.sleep(0.5)
        else:
            sys.exit("FAILED: the Lambda image does not answer")
        if isinstance(answer, dict) and "errorMessage" in answer:
            sys.exit(f"FAILED: the worker answered with an error: {answer}")
        return answer

    def output(self):
        logs = subprocess.run(["docker", "logs", self.id], capture_output=True, text=True)
        return [line for line in (logs.stdout + logs.stderr).splitlines() if line.startswith("{")]

    def stop(self):
        subprocess.run(["docker", "rm", "--force", self.id], check=True, capture_output=True)


def total_metrics(lines):
    total = {}
    for line in map(json.loads, lines):
        for metric in line.get("_aws", {}).get("CloudWatchMetrics", [{}])[0].get("Metrics", []):
            total[metric["Name"]] = total.get(metric["Name"], 0) + line[metric["Name"]]
    return total


def teach_the_stand_in(aws):
    """Adds what moto's CloudFormation leaves out: five resource types, and bucket notifications. Each makes the AWS call
    that CloudFormation would make, with the properties the template works out to."""

    def policy(service, call, **target):
        return lambda p: getattr(aws(service), call)(**{k: p[v] for k, v in target.items()}, Policy=json.dumps(p["PolicyDocument"]))

    def queue_policy(p):
        for url in p["Queues"]:
            aws("sqs").set_queue_attributes(QueueUrl=url, Attributes={"Policy": json.dumps(p["PolicyDocument"])})

    def topic_policy(p):
        for arn in p["Topics"]:
            aws("sns").set_topic_attributes(TopicArn=arn, AttributeName="Policy", AttributeValue=json.dumps(p["PolicyDocument"]))

    def trail(p):
        extra = {k: p[k] for k in ("IsMultiRegionTrail", "IncludeGlobalServiceEvents", "EnableLogFileValidation")}
        aws("cloudtrail").create_trail(Name=p["TrailName"], S3BucketName=p["S3BucketName"], **extra)

    def alarm(p):
        aws("cloudwatch").put_metric_alarm(AlarmName=p["MetricName"], **p)

    makers = {
        "AWS::S3::BucketPolicy": policy("s3", "put_bucket_policy", Bucket="Bucket"),
        "AWS::SQS::QueuePolicy": queue_policy,
        "AWS::SNS::TopicPolicy": topic_policy,
        "AWS::CloudTrail::Trail": trail,
        "AWS::CloudWatch::Alarm": alarm,
    }

    def add(kind, make):
        class Added(CloudFormationModel):
            __module__ = "moto.added.models"  # moto files each class under its module's name
            physical_resource_id = kind

            @staticmethod
            def cloudformation_name_type():
                return ""

            @staticmethod
            def cloudformation_type():
                return kind

            @classmethod
            def create_from_cloudformation_json(cls, resource_name, cloudformation_json, account_id, region_name, **_):
                make(cloudformation_json["Properties"])
                return cls()

        return Added

    # moto also skips a bucket's notifications.
    create_bucket = FakeBucket.create_from_cloudformation_json.__func__

    def with_notifications(cls, resource_name, cloudformation_json, *args, **kwargs):
        bucket = create_bucket(cls, resource_name, cloudformation_json, *args, **kwargs)
        if "EventBridgeConfiguration" in cloudformation_json["Properties"].get("NotificationConfiguration", {}):
            aws("s3").put_bucket_notification_configuration(Bucket=bucket.name, NotificationConfiguration={"EventBridgeConfiguration": {}})
        return bucket

    FakeBucket.create_from_cloudformation_json = classmethod(with_notifications)
    return [add(kind, make) for kind, make in makers.items()]  # kept alive by the caller


def deploy_with_cloudformation(aws, zip_file, arch):
    added = teach_the_stand_in(aws)  # noqa: F841
    code = "code-bucket"
    aws("s3").create_bucket(Bucket=code)
    aws("s3").upload_file(str(zip_file), code, "worker.zip")
    cfn = aws("cloudformation")
    template = (REPO / "deploy/cloudformation/streamgauge.yaml").read_text()
    cfn.validate_template(TemplateBody=template)
    parameters = {"CodeBucket": code, "CodeKey": "worker.zip", "AlertEmail": "oncall@example.com", "Architecture": arch}
    cfn.create_stack(
        StackName="streamgauge",
        TemplateBody=template,
        Capabilities=["CAPABILITY_IAM"],
        Parameters=[{"ParameterKey": k, "ParameterValue": v} for k, v in parameters.items()],
    )
    stack = cfn.describe_stacks(StackName="streamgauge")["Stacks"][0]
    check(stack["StackStatus"] == "CREATE_COMPLETE", "the stack was created")
    out = {o["OutputKey"]: o["OutputValue"] for o in stack["Outputs"]}
    return {
        "logs": out["LogsUrl"],
        "ledger": out["LedgerUrl"],
        "worker": out["WorkerName"],
        "queue": out["QueueUrl"],
        "topic": out["AlertsTopicArn"],
    }


def check_other_choices(aws):
    """The template again with an existing bucket, a KMS key and a locked ledger."""
    aws("s3").create_bucket(Bucket="existing-logs")
    choices = {
        "CodeBucket": "code-bucket",
        "CodeKey": "worker.zip",
        "LogBucketName": "existing-logs",
        "LogKmsKeyArn": f"arn:aws:kms:{REGION}:123456789012:key/abc",
        "LedgerLockDays": "365",
    }
    aws("cloudformation").create_stack(
        StackName="other",
        TemplateBody=(REPO / "deploy/cloudformation/streamgauge.yaml").read_text(),
        Capabilities=["CAPABILITY_IAM"],
        Parameters=[{"ParameterKey": k, "ParameterValue": v} for k, v in choices.items()],
    )
    out = {o["OutputKey"]: o["OutputValue"] for o in aws("cloudformation").describe_stacks(StackName="other")["Stacks"][0]["Outputs"]}
    check(out["LogsUrl"] == "s3://existing-logs", "with an existing bucket, the worker reads that one")
    trails = [t["Name"] for t in aws("cloudtrail").describe_trails()["trailList"]]
    check(trails == ["streamgauge"], "and no second trail is created")
    role = next(r["RoleName"] for r in aws("iam").list_roles()["Roles"] if r["RoleName"].startswith("other-"))
    policy = json.dumps(aws("iam").get_role_policy(RoleName=role, PolicyName="worker")["PolicyDocument"])
    check("kms:Decrypt" in policy and "arn:aws:s3:::existing-logs/*" in policy, "its role may read that bucket and use its key")


def real_changes(plan):
    """What a second plan would change, leaving out two answers that moto words differently from AWS:
    it adds spaces to a queue's redrive policy, and does not say that a bucket uses EventBridge."""

    def same(a, b):
        try:
            return a == b or json.loads(a) == json.loads(b)
        except (TypeError, ValueError):
            return False

    for resource in plan["resource_changes"]:
        change = resource["change"]
        if change["actions"] in (["no-op"], ["read"]):
            continue
        if change["actions"] != ["update"]:
            yield f"{resource['address']}: {change['actions']}"
            continue
        for key, after in change["after"].items():
            if key != "eventbridge" and not same(change["before"].get(key), after):
                yield f"{resource['address']}.{key}"


def deploy_with_terraform(endpoint, zip_file, work, arch):
    terraform = shutil.which("terraform") or shutil.which("tofu")
    if not terraform:
        sys.exit("FAILED: terraform is not installed")
    folder = work / "terraform"
    shutil.copytree(REPO / "deploy/terraform", folder, ignore=shutil.ignore_patterns(".terraform", "*.tfstate*", "examples", "tests"))
    services = "cloudtrail cloudwatch cloudwatchlogs events iam lambda s3 sns sqs sts".split()
    endpoints = "\n".join(f'    {name} = "{endpoint}"' for name in services)
    (folder / "test_provider.tf").write_text(
        f'provider "aws" {{\n  region = "{REGION}"\n  access_key = "test"\n  secret_key = "test"\n'
        f"  s3_use_path_style = true\n  skip_metadata_api_check = true\n  endpoints {{\n{endpoints}\n  }}\n}}\n"
    )

    def run(*args):
        done = subprocess.run([terraform, *args], cwd=folder, capture_output=True, text=True)
        if done.returncode != 0:
            sys.exit(f"FAILED: terraform {args[0]}\n{done.stdout[-3000:]}\n{done.stderr[-3000:]}")
        return done

    run("init", "-input=false", "-no-color")
    variables = [f"-var=worker_zip={zip_file}", f"-var=architecture={arch}", "-var=alert_email=oncall@example.com"]
    applied = run("apply", "-auto-approve", "-input=false", "-no-color", *variables)
    say(re.search(r"Apply complete!.*", applied.stdout).group(0))
    run("plan", "-out=again", "-input=false", "-no-color", *variables)
    changes = list(real_changes(json.loads(run("show", "-json", "again").stdout)))
    check(changes == [], f"a second plan wants no changes {changes or ''}".rstrip())
    out = {k: v["value"] for k, v in json.loads(run("output", "-json").stdout).items()}
    return {
        "logs": out["logs_url"],
        "ledger": out["ledger_url"],
        "worker": out["worker_name"],
        "queue": out["queue_url"],
        "topic": out["alerts_topic_arn"],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("tool", choices=["cloudformation", "terraform"])
    parser.add_argument("--image", action="store_true", help="run the worker in AWS's Lambda base image")
    parser.add_argument("--arch", choices=["x86_64", "arm64"], default="x86_64", help="other than this machine's needs --image and emulation")
    options = parser.parse_args()
    tool, arch = options.tool, options.arch
    zip_file = REPO / f"dist/streamgauge-worker-{arch}.zip"
    gauge = REPO / "target/x86_64-unknown-linux-musl/release/gauge"
    for path in (zip_file, gauge):
        if not path.exists():
            sys.exit(f"{path} is missing. Run `make test-aws`")

    logging.getLogger("werkzeug").setLevel(logging.ERROR)
    work = pathlib.Path(tempfile.mkdtemp())
    server = ThreadedMotoServer(port=0, verbose=False)
    server.start()
    host, port = server.get_host_and_port()
    endpoint = f"http://127.0.0.1:{port}"
    os.environ.update(AWS_ACCESS_KEY_ID="test", AWS_SECRET_ACCESS_KEY="test", AWS_DEFAULT_REGION=REGION)
    aws = lambda service: boto3.client(service, endpoint_url=endpoint, region_name=REGION)  # noqa: E731
    local = {
        "AWS_ENDPOINT": endpoint,
        "AWS_ALLOW_HTTP": "true",
        "AWS_REGION": REGION,
        "AWS_ACCESS_KEY_ID": "test",
        "AWS_SECRET_ACCESS_KEY": "test",
    }

    print(f"Deploying with {tool}")
    if tool == "cloudformation":
        out = deploy_with_cloudformation(aws, zip_file, arch)
    else:
        out = deploy_with_terraform(endpoint, zip_file, work, arch)
    logs, ledger = (out[k].removeprefix("s3://") for k in ("logs", "ledger"))
    s3, sqs = aws("s3"), aws("sqs")

    print("Checking what was deployed")
    worker = aws("lambda").get_function_configuration(FunctionName=out["worker"])
    settings = worker["Environment"]["Variables"]
    check(settings["GAUGE_LOGS"] == out["logs"] and settings["GAUGE_LEDGER"] == out["ledger"], "the worker is told where the logs and the ledger are")
    trigger = aws("lambda").list_event_source_mappings()["EventSourceMappings"][0]
    check(trigger.get("FunctionResponseTypes") == ["ReportBatchItemFailures"], "only failed messages go back to the queue")
    # The stand-in would now run the function in Docker. This script plays Lambda itself instead.
    aws("lambda").update_event_source_mapping(UUID=trigger["UUID"], Enabled=False)
    policy = json.loads(s3.get_bucket_policy(Bucket=ledger)["Policy"])
    denied = {s["Sid"] for s in policy["Statement"] if s["Effect"] == "Deny"}
    check({"OnlyCreateNeverOverwrite", "NeverDelete", "OnlyEncryptedConnections"} <= denied, "the ledger's policy forbids overwriting and deleting")
    # The stand-in applies a "Deny" without reading its conditions, so it would now refuse every write.
    for bucket in (ledger, logs):
        s3.delete_bucket_policy(Bucket=bucket)
    trail = aws("cloudtrail").describe_trails()["trailList"][0]
    check(trail["LogFileValidationEnabled"] and trail["IsMultiRegionTrail"], "the trail writes digests, in every Region")
    alarms = aws("cloudwatch").describe_alarms()["MetricAlarms"]
    check(len(alarms) == 5 and all(a["AlarmActions"] == [out["topic"]] for a in alarms), "five alarms send to the topic")

    print("Making logs with the demo")
    demo = work / "demo"
    subprocess.run([gauge, "demo", "--dir", demo], check=True, stdout=subprocess.DEVNULL)
    package = work / "package"
    shutil.unpack_archive(zip_file, package)
    (package / "bootstrap").chmod(0o755)
    shutil.copy(demo / "expect/cloudtrail.yaml", package / "expect/cloudtrail.yaml")

    # The demo's first seven hours: the field is broken from 03:00, and one file never arrives.
    files = sorted(p for p in (demo / "logs").rglob("*.gz") if re.search(r"_20261214T0[0-6]\d\dZ_|_20261214T0[1-7]0000Z", p.name))
    lost = next(p for p in files if "T0640Z" in p.name)
    for path in sorted(files, key=lambda p: "Digest" in str(p)):
        if path != lost:
            s3.upload_file(str(path), logs, str(path.relative_to(demo / "logs")))

    def messages():
        """What EventBridge put on the queue. The stand-in carries this out for real."""
        while batch := sqs.receive_message(QueueUrl=out["queue"], MaxNumberOfMessages=10).get("Messages"):
            yield batch

    def work_through_queue(function):
        done = 0
        for batch in messages():
            event = {"Records": [{"messageId": m["MessageId"], "body": m["Body"], "eventSource": "aws:sqs"} for m in batch]}
            failed = {f["itemIdentifier"] for f in function.invoke(event)["batchItemFailures"]}
            check(not failed, f"{len(batch)} messages handled") if failed else None
            for m in batch:
                sqs.delete_message(QueueUrl=out["queue"], ReceiptHandle=m["ReceiptHandle"])
            done += len(batch)
        return done

    def start_worker():
        binary, environment = package / "bootstrap", {**settings, **local}
        return LambdaImage(binary, package, environment, arch) if options.image else Lambda(binary, package, environment)

    def ask(rule):
        places = ["--config", package, "--ledger", out["ledger"]]
        answer = subprocess.run([gauge, *places, "ask", rule, "--from", FROM, "--to", TO, "--json"], env=local, check=True, capture_output=True)
        return json.loads(answer.stdout)

    print("Running the worker on what arrived" + (f", in AWS's {arch} Lambda image" if options.image else ""))
    function = start_worker()
    done = work_through_queue(function)
    check(done == len(files) - 1, f"all {done} files reached the queue through EventBridge and were handled")
    metrics = total_metrics(function.output())
    check(metrics["FilesJudged"] == 83 and metrics["DeliveryListsRead"] == 7, "83 log files and 7 digests, each once")
    check(metrics["EventsHeld"] == 33 and metrics["Alerts"] == 0, "no alerts, and 33 events held")
    check(metrics["FilesMissing"] == 1, "the digest gives away the file that never arrived")
    answer = ask("key-scanner-used")
    check(answer["state"] == "blind" and not answer["may_close_as_benign"], "the rule says it is blind")

    print("The same message twice")
    again = {"Records": [{"messageId": "x", "body": json.dumps({"detail": {"bucket": {"name": logs}, "object": {"key": str(files[0].relative_to(demo / "logs"))}}})}]}
    before = len(s3.list_objects_v2(Bucket=ledger)["Contents"])
    function.invoke(again)
    check(len(s3.list_objects_v2(Bucket=ledger)["Contents"]) == before, "a repeated message adds nothing")
    wrong = {"Records": [{"messageId": "y", "body": json.dumps({"detail": {"bucket": {"name": "someone-elses"}, "object": {"key": "k"}}})}]}
    check(function.invoke(wrong)["batchItemFailures"] == [{"itemIdentifier": "y"}], "a message about another bucket is refused, not ignored")
    function.stop()

    print("Repairing the field and deploying again")
    shutil.copy(demo / "sources/cloudtrail.yaml", package / "sources/cloudtrail.yaml")
    function = start_worker()
    result = function.invoke({"rejudge": {"from": "2026-12-14T00:00:00Z"}})
    check((result["held_before"], result["held_after"], len(result["new_alerts"])) == (33, 0, 1), "33 held events judged again: one late alert, none held")
    s3.upload_file(str(lost), logs, str(lost.relative_to(demo / "logs")))
    work_through_queue(function)
    answer = ask("key-scanner-used")
    check(answer["state"] == "fired" and answer["rows"][0]["event_time"] == "2026-12-14T03:17:42Z", "the alert is there, with its original time")
    check(ask("trail-stopped")["may_close_as_benign"], "with the lost file back, quiet is confirmed")
    alerts = [o["Key"].rsplit("/", 1)[0] for o in s3.list_objects_v2(Bucket=ledger, Prefix="alerts/")["Contents"]]
    check(alerts == ["alerts/bucket-deleted/2026-12-14", "alerts/key-scanner-used/2026-12-14"], "one object for each alert under alerts/, which is what sends messages")
    function.stop()

    print("Trying to rewrite the ledger")
    key = s3.list_objects_v2(Bucket=ledger, Prefix="commits/")["Contents"][0]["Key"]
    try:
        s3.put_object(Bucket=ledger, Key=key, Body=b"forged", IfNoneMatch="*")
        sys.exit("FAILED: an existing record was overwritten")
    except s3.exceptions.ClientError as error:
        check(error.response["ResponseMetadata"]["HTTPStatusCode"] == 412, "a create-only write to an existing record is refused")
    verified = subprocess.run([gauge, "--ledger", out["ledger"], "verify"], env=local, capture_output=True, text=True)
    check(verified.returncode == 0, "`gauge verify`: " + verified.stdout.strip())
    if tool == "cloudformation":
        print("Deploying with other choices")
        check_other_choices(aws)
    server.stop()
    shutil.rmtree(work)
    print("Everything passed")


if __name__ == "__main__":
    main()
