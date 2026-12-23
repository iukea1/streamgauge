output "bucket_name" {
  description = "Bucket that the trail writes to."
  value       = aws_s3_bucket.this.id
}

output "trail" {
  description = "The trail."
  value       = aws_cloudtrail.this
}
