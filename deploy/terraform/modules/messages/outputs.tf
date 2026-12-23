output "topic_arn" {
  description = "Subscribe your chat or pager here."
  value       = aws_sns_topic.this.arn
}
