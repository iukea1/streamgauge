output "bucket_name" {
  description = "Name of the ledger bucket."
  # Nothing may write before the policy that forbids overwriting is in place.
  value      = aws_s3_bucket.this.id
  depends_on = [aws_s3_bucket_policy.this]
}

output "reader_policy_arn" {
  description = "IAM policy that allows reading the ledger."
  value       = aws_iam_policy.reader.arn
}

output "lock" {
  description = "The Object Lock in force, or null."
  value       = try(one(aws_s3_bucket_object_lock_configuration.this[0].rule).default_retention[0], null)
}
