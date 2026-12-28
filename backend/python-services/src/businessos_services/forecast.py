"""Weekly demand forecasting with three simple methods, chosen by a backtest.

Each method is judged on what will be asked of it: the total over the same number of weeks, predicted at
earlier dates from the data known then. Sales are not demand: weeks without stock look like weak weeks.
"""

import math
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass
from decimal import Decimal
from typing import Literal

type Method = Literal["seasonal_naive", "moving_average", "exponential_smoothing"]

YEAR = 52
MIN_TRAIN_WEEKS = 8
MIN_SELLING_WEEKS = 4
MIN_BACKTESTS = 4
MAX_BACKTESTS = 52  # a full year, or a season would go unnoticed


@dataclass(frozen=True)
class Forecast:
    quantity: Decimal | None
    method: Method | None
    error_percent: Decimal | None
    backtests: int
    reason: str | None = None


def _moving_average(window: int) -> Callable[[Sequence[float], int], float]:
    return lambda history, weeks: sum(history[-window:]) / window * weeks


def _smoothing(alpha: float) -> Callable[[Sequence[float], int], float]:
    def predict(history: Sequence[float], weeks: int) -> float:
        level = sum(history[:4]) / 4
        for value in history[4:]:
            level += alpha * (value - level)
        return level * weeks

    return predict


def _same_weeks_last_year(history: Sequence[float], weeks: int) -> float:
    start = len(history) - YEAR
    return sum(history[start : start + weeks])


def _candidates(shortest_train: int) -> Iterator[tuple[Method, Callable[[Sequence[float], int], float]]]:
    for window in (4, 8):
        yield "moving_average", _moving_average(window)
    for alpha in (0.1, 0.3, 0.5):
        yield "exponential_smoothing", _smoothing(alpha)
    if shortest_train >= YEAR:
        yield "seasonal_naive", _same_weeks_last_year


def forecast(history: Sequence[float], days: int) -> Forecast:
    """`history` holds net quantities per complete week since the first sale, oldest first."""
    weeks = math.ceil(days / 7)
    periods = min(len(history) - MIN_TRAIN_WEEKS - weeks + 1, MAX_BACKTESTS)
    if periods < MIN_BACKTESTS:
        needed = MIN_TRAIN_WEEKS + weeks + MIN_BACKTESTS - 1
        return Forecast(None, None, None, 0, f"{len(history)} weeks of history, {needed} needed")
    selling = sum(1 for q in history if q > 0)
    if selling < MIN_SELLING_WEEKS:
        return Forecast(None, None, None, 0, f"sold in {selling} weeks, {MIN_SELLING_WEEKS} needed")

    cuts = [len(history) - weeks - i for i in range(periods)]
    actual = [sum(history[c : c + weeks]) for c in cuts]
    best_error, best_method, best_predict = math.inf, None, None
    for method, predict in _candidates(min(cuts)):
        error = sum(abs(predict(history[:c], weeks) - a) for c, a in zip(cuts, actual, strict=True))
        if error < best_error - 1e-9:
            best_error, best_method, best_predict = error, method, predict
    assert best_predict is not None  # noqa: S101
    quantity = Decimal(best_predict(history, weeks) * days / (7 * weeks)).quantize(Decimal("0.001"))
    percent = Decimal(100 * best_error / sum(actual)).quantize(Decimal("0.1")) if sum(actual) > 0 else None
    return Forecast(quantity, best_method, percent, periods)
