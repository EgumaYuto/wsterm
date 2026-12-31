terraform {
  required_version = ">= 1.12"

  # The bucket name contains the account ID, so it is passed to `terraform init` (see website/README.md).
  backend "s3" {
    key          = "website/terraform.tfstate"
    region       = "ap-northeast-1"
    profile      = "workloads-wsterm"
    encrypt      = true
    use_lockfile = true
  }

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.75"
    }
    # The aws provider has no Amplify Gen 3 resources yet (December 2026).
    awscc = {
      source  = "hashicorp/awscc"
      version = "~> 1.112"
    }
    time = {
      source  = "hashicorp/time"
      version = "~> 0.13"
    }
  }
}

provider "aws" {
  region  = local.region
  profile = local.profile

  default_tags {
    tags = local.tags
  }
}

provider "awscc" {
  region  = local.region
  profile = local.profile
}
