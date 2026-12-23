# Add Streamgauge to a trail you already have. Run this in the account and Region that own the log
# bucket, such as your central logging account.
#
# First turn on EventBridge notifications for the bucket. This example does not do it for you,
# because Terraform would replace every other notification the bucket has:
#
#   aws s3api get-bucket-notification-configuration --bucket my-org-cloudtrail
#   # add "EventBridgeConfiguration": {} to what that prints, then put it back

terraform {
  required_version = ">= 1.9"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.0"
    }
  }
}

provider "aws" {
  region = "us-east-1"
}

variable "log_bucket_name" {
  description = "Bucket that CloudTrail already writes to."
  type        = string
}

variable "alert_email" {
  description = "Address for alerts and alarms."
  type        = string
  default     = null
}

module "streamgauge" {
  source = "../.."

  worker_zip       = "${path.module}/../../../../dist/streamgauge-worker-arm64.zip"
  log_bucket_name  = var.log_bucket_name
  ledger_lock_days = 365
  alert_email      = var.alert_email
}

output "streamgauge" {
  value = module.streamgauge
}
