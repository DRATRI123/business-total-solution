from dataclasses import dataclass
from uuid import UUID

import jwt

from .db import Database, maybe_one
from .errors import forbidden, unauthorized


@dataclass(frozen=True)
class Session:
    org: UUID
    user: UUID
    permissions: frozenset[str]

    def require(self, permission: str) -> None:
        if not self.permissions & {"*", permission}:
            raise forbidden(permission)


async def authenticate(db: Database, secret: str, authorization: str | None) -> Session:
    """Same tokens and per-request role lookup as backend/rust-core/src/auth/session.rs."""
    if not authorization or not authorization.startswith("Bearer "):
        raise unauthorized()
    try:
        claims = jwt.decode(
            authorization.removeprefix("Bearer "),
            secret,
            algorithms=["HS256"],
            audience="businessos",
            leeway=5,
            options={"require": ["exp", "aud", "sub", "org"]},
        )
        user, org = UUID(claims["sub"]), UUID(claims["org"])
    except (jwt.PyJWTError, ValueError, TypeError, AttributeError):
        raise unauthorized() from None
    async with db.tenant(org) as conn:
        row = await maybe_one(
            conn,
            "SELECT r.permissions FROM users u"
            " JOIN roles r ON r.organization_id = u.organization_id AND r.id = u.role_id"
            " WHERE u.id = %s AND u.is_active",
            (user,),
        )
    if row is None:
        raise unauthorized()
    return Session(org, user, frozenset(row["permissions"]))
