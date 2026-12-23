# Checks the plan without touching AWS. Run with `terraform test`.

provider "aws" {
  region                      = "us-east-1"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_metadata_api_check     = true
  skip_requesting_account_id  = true
}

override_data {
  target = module.messages.data.aws_caller_identity.current
  values = { account_id = "111122223333" }
}

override_data {
  target = module.cloudtrail[0].data.aws_caller_identity.current
  values = { account_id = "111122223333" }
}

variables {
  # Any file will do for a plan.
  worker_zip = "main.tf"
}

run "without_a_bucket_it_creates_a_trail_with_digests" {
  command = plan

  assert {
    condition     = module.cloudtrail[0].trail.enable_log_file_validation
    error_message = "Without digests nobody can tell that a file went missing."
  }

  assert {
    condition     = module.ledger.lock == null
    error_message = "The lock is off unless asked for."
  }
}

run "with_a_bucket_it_creates_no_trail" {
  command = plan

  variables {
    log_bucket_name = "my-org-cloudtrail"
    log_kms_key_arn = "arn:aws:kms:us-east-1:111122223333:key/abc"
  }

  assert {
    condition     = length(module.cloudtrail) == 0
    error_message = "An existing bucket must be left alone."
  }

  assert {
    condition     = jsondecode(module.worker.file_pattern).detail.bucket.name == ["my-org-cloudtrail"]
    error_message = "The queue must listen to the bucket that was given."
  }

  assert {
    condition     = output.logs_url == "s3://my-org-cloudtrail"
    error_message = "The worker must read the bucket that was given."
  }
}

run "a_lock_can_be_turned_on" {
  command = plan

  variables {
    ledger_lock_days = 365
  }

  assert {
    condition     = module.ledger.lock.days == 365 && module.ledger.lock.mode == "GOVERNANCE"
    error_message = "The lock should last as long as asked."
  }
}

run "refuses_a_bad_name" {
  command = plan

  variables {
    name = "Not Valid"
  }

  expect_failures = [var.name]
}
