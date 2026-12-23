output "function_name" {
  description = "The Lambda function."
  value       = aws_lambda_function.this.function_name
}

output "queue_url" {
  description = "Messages about new files."
  value       = aws_sqs_queue.files.url
}

output "failed_messages_url" {
  description = "Messages the worker gave up on."
  value       = aws_sqs_queue.failed.url
}

output "failed_messages_name" {
  description = "Name of the queue of messages the worker gave up on."
  value       = aws_sqs_queue.failed.name
}

output "file_pattern" {
  description = "Which new objects put a message on the queue, as an EventBridge pattern."
  value       = aws_cloudwatch_event_rule.file_landed.event_pattern
}
