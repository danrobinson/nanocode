use super::{AgentEvent, AgentEventKind};
use crate::pricing::{CostStatus, ServiceTier};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "BillingFields")]
pub struct ModelCallBilling {
    pub service_tier: ServiceTier,
    #[serde(flatten)]
    pub cost: ModelCallCost,
}

#[derive(Deserialize)]
struct BillingFields {
    service_tier: ServiceTier,
    cost_status: CostStatus,
    #[serde(default)]
    cost_nano_usd: Option<u64>,
}

impl TryFrom<BillingFields> for ModelCallBilling {
    type Error = &'static str;

    fn try_from(fields: BillingFields) -> Result<Self, Self::Error> {
        let cost = match (fields.cost_status, fields.cost_nano_usd) {
            (CostStatus::EstimatedFromUsage, Some(amount)) => {
                ModelCallCost::EstimatedFromUsage(amount)
            }
            (CostStatus::ReportedByProvider, Some(amount)) => {
                ModelCallCost::ReportedByProvider(amount)
            }
            (CostStatus::Unpriced, None) => ModelCallCost::Unpriced,
            (CostStatus::UsageNotReported, None) => ModelCallCost::UsageNotReported,
            (CostStatus::Other, _) => ModelCallCost::Other,
            (CostStatus::EstimatedFromUsage | CostStatus::ReportedByProvider, None) => {
                return Err("a priced call has no cost_nano_usd");
            }
            (CostStatus::Unpriced | CostStatus::UsageNotReported, Some(_)) => {
                return Err("a call without a price has a cost_nano_usd");
            }
        };
        Ok(Self {
            service_tier: fields.service_tier,
            cost,
        })
    }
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
    #[serde(other)]
    Other,
}

impl ModelCallCost {
    #[must_use]
    pub const fn status(self) -> CostStatus {
        match self {
            Self::EstimatedFromUsage(_) => CostStatus::EstimatedFromUsage,
            Self::ReportedByProvider(_) => CostStatus::ReportedByProvider,
            Self::Unpriced => CostStatus::Unpriced,
            Self::UsageNotReported => CostStatus::UsageNotReported,
            Self::Other => CostStatus::Other,
        }
    }

    #[must_use]
    pub const fn nano_usd(self) -> Option<u64> {
        match self {
            Self::EstimatedFromUsage(amount) | Self::ReportedByProvider(amount) => Some(amount),
            Self::Unpriced | Self::UsageNotReported | Self::Other => None,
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
        let billing = self.decode_payload::<Payload>()?.billing;
        if billing.is_some_and(|billing| billing.cost == ModelCallCost::Other)
            && crate::sim::mutated(crate::sim::Mutation::UnknownCostStatusRefused)
        {
            return Err(serde::de::Error::custom("unknown cost status"));
        }
        Ok(billing)
    }
}
