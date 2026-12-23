variable "name" {
  description = "Prefix for resource names. Must be the worker's name, which its metrics carry."
  type        = string
}

variable "ledger_bucket_name" {
  description = "Bucket for results. New objects below alerts/ send a message."
  type        = string
}

variable "failed_messages_name" {
  description = "Name of the queue of messages the worker gave up on."
  type        = string
}

variable "email" {
  description = "Address for alerts and alarms."
  type        = string
  default     = null
}
