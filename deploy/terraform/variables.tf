variable "name" {
  description = "Prefix for every resource, and the Deployment dimension of every metric."
  type        = string
  default     = "streamgauge"

  validation {
    condition     = can(regex("^[a-z][a-z0-9-]{1,23}$", var.name))
    error_message = "Use 2 to 24 lower-case letters, digits and hyphens, starting with a letter."
  }
}

variable "worker_zip" {
  description = "Path to the worker's zip file, built with `make package`."
  type        = string
}

variable "log_bucket_name" {
  description = "Bucket that CloudTrail already writes to, in this account and Region. Turn on its Amazon EventBridge notifications first. Leave null to create a new bucket and trail."
  type        = string
  default     = null
}

variable "log_kms_key_arn" {
  description = "KMS key that encrypts the existing log bucket, if there is one."
  type        = string
  default     = null
}

variable "ledger_lock_days" {
  description = "Days for which nobody can delete a record without a special permission (S3 Object Lock, governance mode). 0 means no lock. Decide first: a lock cannot be taken off a bucket later."
  type        = number
  default     = 0

  validation {
    condition     = var.ledger_lock_days >= 0 && var.ledger_lock_days <= 3650
    error_message = "Use 0 to 3650 days."
  }
}

variable "alert_email" {
  description = "Address for alerts and alarms. AWS sends a message to confirm it first."
  type        = string
  default     = null
}

variable "architecture" {
  description = "Must match the zip file: arm64 or x86_64."
  type        = string
  default     = "arm64"

  validation {
    condition     = contains(["arm64", "x86_64"], var.architecture)
    error_message = "Use arm64 or x86_64."
  }
}

variable "memory_size" {
  description = "Megabytes for the worker. A log file is held in memory while it is judged."
  type        = number
  default     = 512
}

variable "max_concurrency" {
  description = "Most workers to run at the same time."
  type        = number
  default     = 10

  validation {
    condition     = var.max_concurrency >= 2 && var.max_concurrency <= 1000
    error_message = "AWS allows 2 to 1000."
  }
}

variable "log_retention_days" {
  description = "Days to keep the worker's own logs."
  type        = number
  default     = 30
}

variable "force_destroy" {
  description = "Let `terraform destroy` delete buckets that still hold logs and results. For test accounts only."
  type        = bool
  default     = false
}
