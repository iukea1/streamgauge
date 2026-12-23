"""Shows what StreamAlert's own CloudTrail parser does with a missing or renamed user agent.

    git clone --branch v3.5.0 https://github.com/airbnb/streamalert
    pip install backoff boto3 google-api-python-client jmespath jsonlines netaddr requests
    python tools/streamalert_parser_check.py streamalert
"""

import copy
import json
import logging
import pathlib
import sys

if len(sys.argv) != 2:
    sys.exit(__doc__)
clone = pathlib.Path(sys.argv[1]).resolve()
sys.path.insert(0, str(clone))
logging.disable(logging.CRITICAL)
from streamalert.classifier.parsers import JSONParser  # noqa: E402

schema = json.loads((clone / "conf/schemas/cloudtrail.json").read_text())["cloudtrail:events"]
event = {
    "awsRegion": "us-east-1",
    "eventID": "1",
    "eventName": "GetCallerIdentity",
    "eventSource": "sts.amazonaws.com",
    "eventTime": "2026-12-14T03:17:42Z",
    "eventType": "AwsApiCall",
    "eventVersion": "1.11",
    "recipientAccountId": "111122223333",
    "requestParameters": None,
    "responseElements": None,
    "userIdentity": {"type": "IAMUser"},
}
cases = {
    "as usual": {"userAgent": "TruffleHog"},
    "missing": {},
    "renamed": {"user_agent": "TruffleHog"},
}
for name, extra in cases.items():
    parser = JSONParser(copy.deepcopy(schema))
    parser.parse({"Records": [{**event, **extra}]})
    seen = [record["userAgent"] for record in parser.parsed_records]
    print(f"{name:9} rules see userAgent = {seen[0]!r}" if seen else f"{name:9} the record is rejected, and rules never see it")
