use super::error::BillingError;

/// Scale for converting per-million-token micro-dollar prices to request costs.
const PRICE_SCALE: i128 = 1_000_000;
/// Half of [`PRICE_SCALE`], added before division to round to the nearest micro-dollar.
const ROUND_BIAS: i128 = 500_000;

/// Provider model pricing in millionths of a US dollar per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelPricing {
    /// Micro-dollars charged per million prompt/input tokens.
    pub prompt_usd_micros_per_million: i64,
    /// Micro-dollars charged per million completion/output tokens.
    pub completion_usd_micros_per_million: i64,
}

impl ModelPricing {
    /// Construct a pricing entry from per-million-token micro-dollar prices.
    #[must_use]
    pub const fn new(
        prompt_usd_micros_per_million: i64,
        completion_usd_micros_per_million: i64,
    ) -> Self {
        Self {
            prompt_usd_micros_per_million,
            completion_usd_micros_per_million,
        }
    }

    /// Compute the request cost in micro-dollars from prompt and completion token counts.
    ///
    /// # Errors
    ///
    /// Returns [`BillingError::InvalidRequest`] for negative token counts or prices, or when
    /// the intermediate or final cost overflows.
    #[must_use = "the computed cost must be inspected"]
    pub fn cost_for_tokens(
        &self,
        prompt_tokens: i64,
        completion_tokens: i64,
    ) -> Result<PricedCost, BillingError> {
        priced_cost(Some(self), prompt_tokens, completion_tokens)
    }
}

/// Why a [`PricedCost`] has its recorded value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CostBasis {
    /// Cost was computed from explicit [`ModelPricing`].
    Priced,
    /// Model pricing was missing; cost is explicitly zero and must not be treated as priced.
    MissingPricingExplicitZero,
}

impl CostBasis {
    /// Returns `true` when pricing was missing and the cost is explicitly zero.
    #[must_use]
    pub const fn explicit_zero(self) -> bool {
        matches!(self, Self::MissingPricingExplicitZero)
    }

    /// Returns `true` when the cost is an explicit unpriced estimate (zero with no pricing).
    #[must_use]
    pub const fn estimated(self) -> bool {
        matches!(self, Self::MissingPricingExplicitZero)
    }
}

/// Computed request cost plus how it was determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricedCost {
    /// Cost in millionths of a US dollar.
    pub cost_usd_micros: i64,
    /// Whether the cost came from pricing or is an explicit missing-pricing zero.
    pub basis: CostBasis,
}

impl PricedCost {
    /// Returns `true` when model pricing was missing and the cost is explicitly zero.
    #[must_use]
    pub const fn explicit_zero(&self) -> bool {
        self.basis.explicit_zero()
    }

    /// Returns `true` when the cost is an explicit estimated/zero cost without pricing.
    #[must_use]
    pub const fn estimated(&self) -> bool {
        self.basis.estimated()
    }
}

/// Compute the cost in micro-dollars for prompt and completion token counts.
///
/// When `pricing` is `None`, the returned cost is zero with
/// [`CostBasis::MissingPricingExplicitZero`]; it is never silently reported as a priced cost.
/// Otherwise each per-million-token price is multiplied by its token count and divided by one
/// million, rounding to the nearest micro-dollar (half up).
///
/// # Errors
///
/// Returns [`BillingError::InvalidRequest`] for negative token counts or prices, or when the
/// intermediate or final cost overflows.
#[must_use = "the computed cost must be inspected"]
pub fn priced_cost(
    pricing: Option<&ModelPricing>,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> Result<PricedCost, BillingError> {
    if prompt_tokens < 0 || completion_tokens < 0 {
        return Err(BillingError::InvalidRequest {
            reason: "token counts must be non-negative".to_owned(),
        });
    }
    let Some(pricing) = pricing else {
        return Ok(PricedCost {
            cost_usd_micros: 0,
            basis: CostBasis::MissingPricingExplicitZero,
        });
    };
    if pricing.prompt_usd_micros_per_million < 0 || pricing.completion_usd_micros_per_million < 0 {
        return Err(BillingError::InvalidRequest {
            reason: "model pricing must be non-negative".to_owned(),
        });
    }
    let prompt_total = i128::from(prompt_tokens)
        .checked_mul(i128::from(pricing.prompt_usd_micros_per_million))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "prompt cost overflow".to_owned(),
        })?;
    let completion_total = i128::from(completion_tokens)
        .checked_mul(i128::from(pricing.completion_usd_micros_per_million))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "completion cost overflow".to_owned(),
        })?;
    let scaled = prompt_total
        .checked_add(completion_total)
        .and_then(|total| total.checked_add(ROUND_BIAS))
        .ok_or_else(|| BillingError::InvalidRequest {
            reason: "combined cost overflow".to_owned(),
        })?;
    let micros = scaled / PRICE_SCALE;
    let cost_usd_micros = i64::try_from(micros).map_err(|_| BillingError::InvalidRequest {
        reason: "cost exceeds i64 micro-dollar range".to_owned(),
    })?;
    Ok(PricedCost {
        cost_usd_micros,
        basis: CostBasis::Priced,
    })
}
