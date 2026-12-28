from typing import Annotated, Any

from fastapi import APIRouter, Query

from .. import insights
from ..schemas import CustomerScore, DemandForecastPage, Page, ProviderInfo, RepeatPurchasePage
from .deps import Listing, Reader, ReportReader

router = APIRouter()


@router.get("/insights/repeat-purchase", response_model=RepeatPurchasePage, tags=["insights"])
async def repeat_purchase(
    ctx: Reader, page: Listing, within_days: Annotated[int, Query(ge=0, le=90)] = 7
) -> Any:
    async with ctx.tx() as conn:
        due, insufficient = await insights.repeat_purchases(conn, page.pattern, within_days)
    window = due[page.offset : page.offset + page.per_page]
    return {**page.page_of(window, len(due)), "insufficient_data_count": insufficient}


@router.get("/insights/customers", response_model=Page[CustomerScore], tags=["insights"])
async def customers(ctx: Reader, page: Listing) -> Any:
    async with ctx.tx() as conn:
        scores = await insights.customer_scores(conn, page.pattern)
    return page.page_of(scores[page.offset : page.offset + page.per_page], len(scores))


@router.get("/insights/demand-forecast", response_model=DemandForecastPage, tags=["insights"])
async def demand_forecast(
    ctx: ReportReader, page: Listing, days: Annotated[int, Query(ge=1, le=180)] = 30
) -> Any:
    async with ctx.tx() as conn:
        items, total, today = await insights.demand_forecasts(
            conn, page.pattern, days, page.per_page, page.offset
        )
    return {**page.page_of(items, total), "days": days, "as_of": today}


@router.get("/providers", response_model=list[ProviderInfo], tags=["providers"])
async def providers(ctx: Reader) -> Any:
    s = ctx.state.settings
    webhooks = {
        "email": s.email_webhook_secret is not None,
        "sms": s.sms_webhook_secret is not None,
        "whatsapp": s.whatsapp_app_secret is not None and s.whatsapp_verify_token is not None,
    }
    return [
        {
            "channel": channel,
            "provider": p.name,
            "configured": not p.sandbox,
            "sandbox": p.sandbox,
            "webhook_configured": webhooks[channel],
        }
        for channel, p in ctx.state.providers.items()
    ]
