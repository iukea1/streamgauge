variable "name" {
  description = "Prefix for resource names."
  type        = string
}

variable "lock_days" {
  description = "Days of S3 Object Lock in governance mode. 0 means no lock."
  type        = number
  default     = 0
}

variable "force_destroy" {
  description = "Let Terraform delete the bucket while it holds records. For test accounts only."
  type        = bool
  default     = false
}
