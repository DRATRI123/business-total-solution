import asyncio
import logging
from collections.abc import AsyncIterator
from contextlib import asynccontextmanager
from typing import Any

import psycopg
import uvicorn
from fastapi import APIRouter, FastAPI, HTTPException, Request, Response
from fastapi.exceptions import RequestValidationError
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import JSONResponse
from starlette.exceptions import HTTPException as StarletteHTTPException
from starlette.types import ASGIApp, Message, Receive, Scope, Send

from ..config import Settings, load_settings
from ..db import Database
from ..errors import ApiError
from ..providers.registry import Providers, build_providers, close_providers
from ..schemas import ErrorBody
from . import campaigns, insights, public, segments, suppressions
from .deps import State

log = logging.getLogger("marketing.api")

PREFIX = "/api/marketing/v1"
MAX_BODY = 1_000_000


class Guard:
    """Limits request bodies and turns crashes into the shared error body. It sits inside the CORS
    middleware, so that browsers can read both answers."""

    def __init__(self, app: ASGIApp) -> None:
        self._app = app

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        if scope["type"] != "http":
            await self._app(scope, receive, send)
            return
        size, started = 0, False

        async def limited() -> Message:
            nonlocal size
            message = await receive()
            size += len(message.get("body", b""))
            if size > MAX_BODY:
                raise HTTPException(413, "the request is too large")
            return message

        async def watched(message: Message) -> None:
            nonlocal started
            started = True
            await send(message)

        try:
            await self._app(scope, limited, watched)
        except Exception as e:
            if started:
                raise
            await _internal_error(e)(scope, receive, send)


def _error(status: int, code: str, message: str, fields: dict[str, str] | None = None) -> JSONResponse:
    detail: dict[str, Any] = {"code": code, "message": message}
    if fields:
        detail["fields"] = fields
    return JSONResponse({"error": detail}, status_code=status)


async def _api_error(_: Request, e: Exception) -> Response:
    assert isinstance(e, ApiError)  # noqa: S101
    return _error(e.status, e.code, e.message, e.fields)


async def _http_error(_: Request, e: Exception) -> Response:
    assert isinstance(e, StarletteHTTPException)  # noqa: S101
    codes = {404: "NOT_FOUND", 405: "METHOD_NOT_ALLOWED", 413: "PAYLOAD_TOO_LARGE"}
    return _error(e.status_code, codes.get(e.status_code, "VALIDATION_FAILED"), str(e.detail))


async def _validation_error(_: Request, e: Exception) -> Response:
    assert isinstance(e, RequestValidationError)  # noqa: S101
    fields: dict[str, str] = {}
    for problem in e.errors():
        path = ".".join(str(p) for p in problem["loc"][1:])
        message = problem["msg"].removeprefix("Value error, ")
        if not path and ": " in message:  # model-level checks name their field themselves
            path, _, message = message.partition(": ")
        fields.setdefault(path or "body", message)
    first, message = next(iter(fields.items()))
    return _error(422, "VALIDATION_FAILED", f"{first}: {message}", fields)


async def _database_error(_: Request, e: Exception) -> Response:
    """Same mapping as backend/rust-core/src/error.rs."""
    match e:
        case psycopg.errors.UniqueViolation():
            return _error(409, "DUPLICATE", f"already exists ({e.diag.constraint_name})")
        case psycopg.errors.ForeignKeyViolation():
            return _error(422, "VALIDATION_FAILED", f"refers to a missing record ({e.diag.constraint_name})")
        case (
            psycopg.errors.SerializationFailure()
            | psycopg.errors.DeadlockDetected()
            | psycopg.errors.LockNotAvailable()
        ):
            return _error(409, "RETRY", "busy, please retry")
        case psycopg.DataError():
            return _error(422, "VALIDATION_FAILED", "a value is out of range or has an unsupported character")
    return _internal_error(e)


def _internal_error(e: Exception) -> Response:
    log.error("request failed", exc_info=e)
    return _error(500, "INTERNAL", "internal error")


def create_app(settings: Settings, db: Database, providers: Providers) -> FastAPI:
    app = FastAPI(
        title="BusinessOS marketing",
        openapi_url=f"{PREFIX}/openapi.json",
        docs_url=None,
        redoc_url=None,
        redirect_slashes=False,
    )
    app.state.deps = State(settings, db, providers)

    app.add_middleware(Guard)
    app.add_middleware(
        CORSMiddleware,
        allow_origins=settings.origins,
        allow_credentials=True,
        allow_methods=["GET", "POST", "PUT", "DELETE"],
        allow_headers=["Authorization", "Content-Type", "Idempotency-Key", "X-Client-Type"],
        max_age=3600,
    )
    app.add_exception_handler(ApiError, _api_error)
    app.add_exception_handler(StarletteHTTPException, _http_error)
    app.add_exception_handler(RequestValidationError, _validation_error)
    app.add_exception_handler(psycopg.Error, _database_error)

    errors: dict[int | str, dict[str, Any]] = {
        s: {"model": ErrorBody} for s in (401, 403, 404, 409, 422, 500)
    }
    v1 = APIRouter(prefix=PREFIX, responses=errors)
    for module in (segments, campaigns, suppressions, insights, public):
        v1.include_router(module.router)
    app.include_router(v1)

    @app.get("/health", status_code=204, include_in_schema=False)
    async def health() -> Response:
        try:
            await db.ping()
        except psycopg.Error:
            return Response(status_code=503)
        return Response(status_code=204)

    return app


@asynccontextmanager
async def _running(settings: Settings) -> AsyncIterator[FastAPI]:
    providers = build_providers(settings)
    async with Database(settings.database_url.get_secret_value(), settings.db_max_connections) as db:
        try:
            yield create_app(settings, db, providers)
        finally:
            await close_providers(providers)


async def _serve(settings: Settings) -> None:
    host, _, port = settings.marketing_bind_addr.rpartition(":")
    async with _running(settings) as app:
        # No access log: unsubscribe links are secrets.
        config = uvicorn.Config(
            app, host=host.strip("[]"), port=int(port), access_log=False, server_header=False, lifespan="off"
        )
        await uvicorn.Server(config).serve()


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s %(message)s")
    settings = load_settings()
    try:
        asyncio.run(_serve(settings))
    except (RuntimeError, ValueError, psycopg.Error) as e:
        raise SystemExit(f"API cannot start: {e}") from None


if __name__ == "__main__":
    main()
