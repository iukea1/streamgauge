variable "name" {
  description = "Prefix for resource names, and the Deployment dimension of every metric."
  type        = string
}

variable "zip_file" {
  description = "Path to the worker's zip file."
  type        = string
}

variable "architecture" {
  description = "arm64 or x86_64. Must match the zip file."
  type        = string
  default     = "arm64"
}

variable "memory_size" {
  description = "Megabytes."
  type        = number
  default     = 512
}

variable "max_concurrency" {
  description = "Most workers to run at the same time."
  type        = number
  default     = 10
}

variable "log_retention_days" {
  description = "Days to keep the worker's own logs."
  type        = number
  default     = 30
}

variable "log_bucket_name" {
  description = "Bucket that CloudTrail writes to. Its EventBridge notifications must be on."
  type        = string
}

variable "log_kms_key_arn" {
  description = "KMS key of the log bucket, if there is one."
  type        = string
  default     = null
}

variable "ledger_bucket_name" {
  description = "Bucket for results."
  type        = string
}
