terraform {
  # 1.10 is the floor for use_lockfile below.
  required_version = ">= 1.10"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.37"
    }
  }

  backend "s3" {
    bucket = "jluszcz-tf-state"
    key    = "mistermanager"
    region = "us-east-2"

    # S3-native locking; no DynamoDB table required.
    use_lockfile = true
  }
}

variable "aws_region" {
  type    = string
  default = "us-east-2"
}

provider "aws" {
  region = var.aws_region

  default_tags {
    tags = {
      ManagedBy = "terraform"
      Repo      = "MisterManager"
    }
  }
}

module "backup" {
  source = "git::https://github.com/jluszcz/finance-utils.git//terraform/backup?ref=terraform-v1.0.0"

  name = "mistermanager"

  # Restores are rare, so Infrequent Access's retrieval charge is the cheaper
  # side of the trade. 30 days is its minimum billable duration.
  transition_to_ia_days = 30
}

# What the `credential_process` line in the AWS profile names.
output "backup_role_arn" {
  value = module.backup.role_arn
}

output "backup_profile_arn" {
  value = module.backup.profile_arn
}

# What goes in config.toml's `bucket`.
output "backup_bucket" {
  value = module.backup.bucket
}

# Without these, a state that holds the resources at the root would have its
# live backup bucket destroyed and recreated.
moved {
  from = aws_s3_bucket.backup
  to   = module.backup.aws_s3_bucket.backup
}

moved {
  from = aws_s3_bucket_public_access_block.backup
  to   = module.backup.aws_s3_bucket_public_access_block.backup
}

moved {
  from = aws_s3_bucket_server_side_encryption_configuration.backup
  to   = module.backup.aws_s3_bucket_server_side_encryption_configuration.backup
}

moved {
  from = aws_s3_bucket_lifecycle_configuration.backup
  to   = module.backup.aws_s3_bucket_lifecycle_configuration.backup
}

moved {
  from = aws_iam_role.backup
  to   = module.backup.aws_iam_role.backup
}

moved {
  from = aws_iam_role_policy.backup
  to   = module.backup.aws_iam_role_policy.backup
}

moved {
  from = aws_rolesanywhere_profile.backup
  to   = module.backup.aws_rolesanywhere_profile.backup
}
