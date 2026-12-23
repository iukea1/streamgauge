variable "name" {
  description = "Name of the trail, and prefix for the bucket."
  type        = string
}

variable "force_destroy" {
  description = "Let Terraform delete the bucket while it holds logs. For test accounts only."
  type        = bool
  default     = false
}
