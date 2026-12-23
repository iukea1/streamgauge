output "ledger_url" {
  description = "Pass this to `gauge --ledger`."
  value       = "s3://${module.ledger.bucket_name}"
}

output "logs_url" {
  description = "Pass this to `gauge --logs`."
  value       = "s3://${local.log_bucket}"
}

output "worker_name" {
  description = "The Lambda function."
  value       = module.worker.function_name
}

output "queue_url" {
  description = "Messages about new files."
  value       = module.worker.queue_url
}

output "failed_messages_url" {
  description = "Messages the worker gave up on."
  value       = module.worker.failed_messages_url
}

output "alerts_topic_arn" {
  description = "Subscribe your chat or pager here."
  value       = module.messages.topic_arn
}

output "reader_policy_arn" {
  description = "Attach this to the role of a person or agent who only asks questions."
  value       = module.ledger.reader_policy_arn
}
