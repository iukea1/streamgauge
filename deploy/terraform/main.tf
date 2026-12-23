# Streamgauge on AWS. Four parts, each a module:
#
#   cloudtrail  a new trail and log bucket, only when no existing bucket is given
#   ledger      the append-only bucket that holds every result
#   worker      one queue and one Lambda function
#   messages    alerts and alarms

locals {
  create_trail = var.log_bucket_name == null
  log_bucket   = local.create_trail ? module.cloudtrail[0].bucket_name : var.log_bucket_name
}

module "cloudtrail" {
  source = "./modules/cloudtrail"
  count  = local.create_trail ? 1 : 0

  name          = var.name
  force_destroy = var.force_destroy
}

module "ledger" {
  source = "./modules/ledger"

  name          = var.name
  lock_days     = var.ledger_lock_days
  force_destroy = var.force_destroy
}

module "worker" {
  source = "./modules/worker"

  name               = var.name
  zip_file           = var.worker_zip
  architecture       = var.architecture
  memory_size        = var.memory_size
  max_concurrency    = var.max_concurrency
  log_retention_days = var.log_retention_days
  log_bucket_name    = local.log_bucket
  log_kms_key_arn    = var.log_kms_key_arn
  ledger_bucket_name = module.ledger.bucket_name
}

module "messages" {
  source = "./modules/messages"

  name                 = var.name
  ledger_bucket_name   = module.ledger.bucket_name
  failed_messages_name = module.worker.failed_messages_name
  email                = var.alert_email
}
