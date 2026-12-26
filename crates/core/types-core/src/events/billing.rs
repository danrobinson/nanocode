use super::{AgentEvent, AgentEventKind};
use crate::pricing::{CostStatus, ServiceTier};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelCallBilling {
    pub service_tier: ServiceTier,
    #[serde(flatten)]
    pub cost: ModelCallCost,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "cost_status",
    content = "cost_nano_usd",
    rename_all = "snake_case"
)]
#[non_exhaustive]
pub enum ModelCallCost {
    EstimatedFromUsage(u64),
    ReportedByProvider(u64),
    Unpriced,
    UsageNotReported,
}

impl ModelCallCost {
    #[must_use]
    pub const fn status(self) -> CostStatus {
        match self {
            Self::EstimatedFromUsage(_) => CostStatus::EstimatedFromUsage,
            Self::ReportedByProvider(_) => CostStatus::ReportedByProvider,
            Self::Unpriced => CostStatus::Unpriced,
            Self::UsageNotReported => CostStatus::UsageNotReported,
        }
    }

    #[must_use]
    pub const fn nano_usd(self) -> Option<u64> {
        match self {
            Self::EstimatedFromUsage(amount) | Self::ReportedByProvider(amount) => Some(amount),
            Self::Unpriced | Self::UsageNotReported => None,
        }
    }
}

impl AgentEvent {
    pub fn model_call_billing(&self) -> Result<Option<ModelCallBilling>, serde_json::Error> {
        #[derive(Deserialize)]
        struct Payload {
            billing: Option<ModelCallBilling>,
        }
        if self.kind != AgentEventKind::ModelCallCompleted {
            return Ok(None);
        }
        self.decode_payload::<Payload>().map(|value| value.billing)
    }
}
