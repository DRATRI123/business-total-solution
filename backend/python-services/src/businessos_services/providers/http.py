"""Shared mapping of HTTP failures to 'safe to retry', 'never retry' and 'unknown'."""

from typing import Any

import httpx

from .base import PermanentError, TransientError, UnknownOutcomeError


def client(timeout: float, transport: httpx.AsyncBaseTransport | None) -> httpx.AsyncClient:
    return httpx.AsyncClient(timeout=timeout, transport=transport, follow_redirects=False)


async def post(http: httpx.AsyncClient, url: str, **kwargs: Any) -> httpx.Response:
    # Error texts name the exception only: httpx messages can contain the URL and its keys.
    try:
        return await http.post(url, **kwargs)
    except (httpx.ConnectError, httpx.ConnectTimeout, httpx.PoolTimeout, httpx.ProxyError) as e:
        raise TransientError(f"cannot reach the provider ({type(e).__name__})") from e
    except (httpx.HTTPError, httpx.InvalidURL) as e:
        raise UnknownOutcomeError(f"no answer from the provider ({type(e).__name__})") from e


def retry_after(response: httpx.Response) -> float | None:
    value = response.headers.get("retry-after", "")
    return min(float(value), 3600.0) if value.isascii() and value.isdigit() else None


def failure(response: httpx.Response, detail: str) -> Exception:
    text = f"provider answered {response.status_code}{': ' + detail if detail else ''}"[:400]
    status = response.status_code
    if status in (502, 504):
        return UnknownOutcomeError(text)  # a gateway gave up waiting; the request may have been processed
    if status in (401, 403, 408, 425, 429) or status >= 500:
        return TransientError(text, retry_after=retry_after(response))
    return PermanentError(text)


def json_body(response: httpx.Response) -> Any:
    try:
        return response.json()
    except ValueError:
        return None
