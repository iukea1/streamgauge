# Try Streamgauge in a test account: a new trail, a new log bucket, and buckets that can be
# deleted again with `terraform destroy`.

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

module "streamgauge" {
  source = "../.."

  worker_zip    = "${path.module}/../../../../dist/streamgauge-worker-arm64.zip"
  force_destroy = true
}

output "streamgauge" {
  value = module.streamgauge
}
