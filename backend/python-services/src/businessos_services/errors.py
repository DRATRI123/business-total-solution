class ApiError(Exception):
    def __init__(self, status: int, code: str, message: str, fields: dict[str, str] | None = None) -> None:
        super().__init__(message)
        self.status, self.code, self.message, self.fields = status, code, message, fields or {}


def unauthorized() -> ApiError:
    return ApiError(401, "UNAUTHORIZED", "authentication required")


def forbidden(permission: str) -> ApiError:
    return ApiError(403, "FORBIDDEN", f"requires permission {permission}")


def not_found(what: str) -> ApiError:
    return ApiError(404, "NOT_FOUND", f"{what} not found")


def invalid(field: str, problem: str) -> ApiError:
    return ApiError(422, "VALIDATION_FAILED", f"{field}: {problem}", {field: problem})


def invalid_state(message: str) -> ApiError:
    return ApiError(409, "INVALID_STATE", message)
