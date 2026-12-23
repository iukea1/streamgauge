# One queue and one function. A file lands, EventBridge puts a message on the queue, and the
# function judges the file.

data "aws_partition" "current" {}

locals {
  timeout         = 120
  log_bucket_arn  = "arn:${data.aws_partition.current.partition}:s3:::${var.log_bucket_name}"
  ledger_arn      = "arn:${data.aws_partition.current.partition}:s3:::${var.ledger_bucket_name}"
  fourteen_days_s = 1209600
}

# ---- Queue ----

resource "aws_sqs_queue" "files" {
  name                    = "${var.name}-files"
  sqs_managed_sse_enabled = true
  # AWS advises six times the function's timeout.
  visibility_timeout_seconds = 6 * local.timeout
  message_retention_seconds  = local.fourteen_days_s

  redrive_policy = jsonencode({
    deadLetterTargetArn = aws_sqs_queue.failed.arn
    maxReceiveCount     = 5
  })
}

resource "aws_sqs_queue" "failed" {
  name                      = "${var.name}-failed"
  sqs_managed_sse_enabled   = true
  message_retention_seconds = local.fourteen_days_s
}

resource "aws_cloudwatch_event_rule" "file_landed" {
  name        = "${var.name}-file-landed"
  description = "A log file or a digest landed in the log bucket."

  event_pattern = jsonencode({
    source        = ["aws.s3"]
    "detail-type" = ["Object Created"]
    detail = {
      bucket = { name = [var.log_bucket_name] }
      object = { key = [{ suffix = ".json.gz" }] }
    }
  })
}

resource "aws_cloudwatch_event_target" "queue" {
  rule      = aws_cloudwatch_event_rule.file_landed.name
  target_id = "queue"
  arn       = aws_sqs_queue.files.arn
}

data "aws_iam_policy_document" "queue" {
  statement {
    sid       = "LogFileMessages"
    actions   = ["sqs:SendMessage"]
    resources = [aws_sqs_queue.files.arn]

    principals {
      type        = "Service"
      identifiers = ["events.amazonaws.com"]
    }

    condition {
      test     = "ArnEquals"
      variable = "aws:SourceArn"
      values   = [aws_cloudwatch_event_rule.file_landed.arn]
    }
  }
}

resource "aws_sqs_queue_policy" "files" {
  queue_url = aws_sqs_queue.files.id
  policy    = data.aws_iam_policy_document.queue.json
}

# ---- Function ----

resource "aws_cloudwatch_log_group" "this" {
  name              = "/aws/lambda/${var.name}-worker"
  retention_in_days = var.log_retention_days
}

resource "aws_lambda_function" "this" {
  function_name    = "${var.name}-worker"
  description      = "Judges each log file as it lands."
  runtime          = "provided.al2023"
  handler          = "bootstrap"
  architectures    = [var.architecture]
  filename         = var.zip_file
  source_code_hash = filebase64sha256(var.zip_file)
  memory_size      = var.memory_size
  timeout          = local.timeout
  role             = aws_iam_role.this.arn

  environment {
    variables = {
      GAUGE_LOGS       = "s3://${var.log_bucket_name}"
      GAUGE_LEDGER     = "s3://${var.ledger_bucket_name}"
      GAUGE_DEPLOYMENT = var.name
    }
  }

  depends_on = [aws_cloudwatch_log_group.this, aws_iam_role_policy.this]
}

resource "aws_lambda_event_source_mapping" "this" {
  event_source_arn = aws_sqs_queue.files.arn
  function_name    = aws_lambda_function.this.arn
  batch_size       = 10
  # Only the messages that failed go back to the queue.
  function_response_types = ["ReportBatchItemFailures"]

  scaling_config {
    maximum_concurrency = var.max_concurrency
  }
}

# ---- What the function may do ----

data "aws_iam_policy_document" "assume" {
  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["lambda.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "this" {
  name_prefix        = "${var.name}-worker-"
  assume_role_policy = data.aws_iam_policy_document.assume.json
}

data "aws_iam_policy_document" "this" {
  statement {
    sid       = "ReadLogs"
    actions   = ["s3:GetObject"]
    resources = ["${local.log_bucket_arn}/*"]
  }

  # Without s3:ListBucket, S3 answers 403 for a file that does not exist, and a missing log file
  # could not be told from a permission problem.
  statement {
    sid       = "TellMissingFromForbidden"
    actions   = ["s3:ListBucket"]
    resources = [local.log_bucket_arn, local.ledger_arn]
  }

  statement {
    sid       = "AddToTheLedger"
    actions   = ["s3:GetObject", "s3:PutObject"]
    resources = ["${local.ledger_arn}/*"]
  }

  statement {
    sid       = "TakeMessages"
    actions   = ["sqs:ReceiveMessage", "sqs:DeleteMessage", "sqs:GetQueueAttributes"]
    resources = [aws_sqs_queue.files.arn]
  }

  statement {
    sid       = "WriteLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.this.arn}:*"]
  }

  dynamic "statement" {
    for_each = var.log_kms_key_arn == null ? [] : [var.log_kms_key_arn]

    content {
      sid       = "DecryptLogs"
      actions   = ["kms:Decrypt"]
      resources = [statement.value]
    }
  }
}

resource "aws_iam_role_policy" "this" {
  name   = "worker"
  role   = aws_iam_role.this.id
  policy = data.aws_iam_policy_document.this.json
}
