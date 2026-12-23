# Tells people about alerts, and about anything that would make silence meaningless.

data "aws_caller_identity" "current" {}

resource "aws_sns_topic" "this" {
  name = "${var.name}-alerts"
}

resource "aws_sns_topic_subscription" "email" {
  count     = var.email == null ? 0 : 1
  topic_arn = aws_sns_topic.this.arn
  protocol  = "email"
  endpoint  = var.email
}

data "aws_iam_policy_document" "topic" {
  statement {
    sid       = "AlertMessages"
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.this.arn]

    principals {
      type        = "Service"
      identifiers = ["events.amazonaws.com"]
    }

    condition {
      test     = "ArnEquals"
      variable = "aws:SourceArn"
      values   = [aws_cloudwatch_event_rule.alert_written.arn]
    }
  }

  statement {
    sid       = "AlarmMessages"
    actions   = ["sns:Publish"]
    resources = [aws_sns_topic.this.arn]

    principals {
      type        = "Service"
      identifiers = ["cloudwatch.amazonaws.com"]
    }

    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [data.aws_caller_identity.current.account_id]
    }
  }
}

resource "aws_sns_topic_policy" "this" {
  arn    = aws_sns_topic.this.arn
  policy = data.aws_iam_policy_document.topic.json
}

# ---- A rule fired ----

resource "aws_cloudwatch_event_rule" "alert_written" {
  name        = "${var.name}-alert-written"
  description = "A rule fired. The object's name holds the rule and the day."

  event_pattern = jsonencode({
    source        = ["aws.s3"]
    "detail-type" = ["Object Created"]
    detail = {
      bucket = { name = [var.ledger_bucket_name] }
      object = { key = [{ prefix = "alerts/" }] }
    }
  })
}

resource "aws_cloudwatch_event_target" "topic" {
  rule      = aws_cloudwatch_event_rule.alert_written.name
  target_id = "topic"
  arn       = aws_sns_topic.this.arn

  input_transformer {
    input_paths = {
      bucket = "$.detail.bucket.name"
      key    = "$.detail.object.key"
    }
    input_template = "\"Streamgauge alert. Read it at s3://<bucket>/<key>\""
  }
}

# ---- Something was not seen ----

locals {
  # Each of these numbers should be zero.
  should_be_zero = {
    events-held = {
      metric      = "EventsHeld"
      description = "Some rules could not judge some events, because a field is missing. Run `gauge ask` to see which."
    }
    files-missing = {
      metric      = "FilesMissing"
      description = "CloudTrail says it sent files that are not in the bucket."
    }
    files-unreadable = {
      metric      = "FilesUnreadable"
      description = "A log file arrived that could not be read."
    }
  }
}

resource "aws_cloudwatch_metric_alarm" "should_be_zero" {
  for_each = local.should_be_zero

  alarm_name          = "${var.name}-${each.key}"
  alarm_description   = each.value.description
  namespace           = "Streamgauge"
  metric_name         = each.value.metric
  dimensions          = { Deployment = var.name }
  statistic           = "Sum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "notBreaching"
  alarm_actions       = [aws_sns_topic.this.arn]
}

resource "aws_cloudwatch_metric_alarm" "silence" {
  alarm_name          = "${var.name}-silence"
  alarm_description   = "No digest for three hours. CloudTrail sends one every hour even when nothing happens, so something is broken."
  namespace           = "Streamgauge"
  metric_name         = "DeliveryListsRead"
  dimensions          = { Deployment = var.name }
  statistic           = "Sum"
  period              = 3600
  evaluation_periods  = 3
  threshold           = 1
  comparison_operator = "LessThanThreshold"
  # No numbers at all is the very thing to worry about.
  treat_missing_data = "breaching"
  alarm_actions      = [aws_sns_topic.this.arn]
}

resource "aws_cloudwatch_metric_alarm" "failed_messages" {
  alarm_name          = "${var.name}-failed-messages"
  alarm_description   = "The worker gave up on a message after five tries. The file it names has not been judged."
  namespace           = "AWS/SQS"
  metric_name         = "ApproximateNumberOfMessagesVisible"
  dimensions          = { QueueName = var.failed_messages_name }
  statistic           = "Maximum"
  period              = 300
  evaluation_periods  = 1
  threshold           = 0
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "notBreaching"
  alarm_actions       = [aws_sns_topic.this.arn]
}
