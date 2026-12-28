from collections.abc import Callable
from contextlib import AbstractAsyncContextManager
from dataclasses import dataclass
from typing import Annotated, Any

from fastapi import Depends, Query, Request

from ..auth import Session, authenticate
from ..config import Settings
from ..db import Conn, Database
from ..providers.registry import Providers


@dataclass(frozen=True)
class State:
    settings: Settings
    db: Database
    providers: Providers


def get_state(request: Request) -> State:
    state: State = request.app.state.deps
    return state


type StateDep = Annotated[State, Depends(get_state)]


@dataclass(frozen=True)
class Context:
    session: Session
    state: State

    def tx(self) -> AbstractAsyncContextManager[Conn]:
        return self.state.db.tenant(self.session.org)


def allowed(permission: str) -> Any:
    async def check(request: Request, state: Annotated[State, Depends(get_state)]) -> Context:
        session = await authenticate(
            state.db, state.settings.jwt_secret.get_secret_value(), request.headers.get("authorization")
        )
        session.require(permission)
        return Context(session, state)

    dependency: Callable[..., Any] = check
    return Depends(dependency)


type Reader = Annotated[Context, allowed("marketing.read")]
type Manager = Annotated[Context, allowed("marketing.manage")]
type ReportReader = Annotated[Context, allowed("reports.read")]


class ListParams:
    """Same rules as ListQuery in crates/contracts: values are clamped, wildcards in q are literal."""

    def __init__(
        self,
        q: str | None = None,
        page: Annotated[int, Query(description="From 1")] = 1,
        per_page: Annotated[int, Query(description="1 to 200")] = 50,
    ) -> None:
        self.page = max(1, min(page, 1_000_000))
        self.per_page = max(1, min(per_page, 200))
        self.offset = (self.page - 1) * self.per_page
        term = (q or "").strip().replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_")
        self.pattern = f"%{term}%"

    def page_of(self, items: list[Any], total: int) -> dict[str, Any]:
        return {"items": items, "total": total, "page": self.page, "per_page": self.per_page}


type Listing = Annotated[ListParams, Depends()]
