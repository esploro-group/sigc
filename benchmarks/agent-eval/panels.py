"""Shared innovations, 12 fictional assets, 180 weekdays after the initial row."""

import csv
import random
from datetime import date, timedelta
from statistics import mean, pstdev


def generate(path, mode, seed=83):
    if mode not in ("null", "reversal", "break"):
        raise ValueError(mode)
    rng = random.Random(seed)
    day = date(2024, 1, 2)
    history = [[100.0] * 12]
    with path.open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["date"] + [f"S{i:02d}" for i in range(12)])
        writer.writerow([day, *history[0]])
        for t in range(1, 181):
            day += timedelta(days=1)
            while day.weekday() >= 5:
                day += timedelta(days=1)
            noise = [rng.gauss(0, 0.01) for _ in range(12)]
            drift = [0.0] * 12
            if t > 5 and (mode == "reversal" or (mode == "break" and t <= 120)):
                past = [1 - a / b for a, b in zip(history[-1], history[-6])]
                mu, sd = mean(past), pstdev(past)
                drift = [0.004 * (x - mu) / sd for x in past]
            history.append(
                [p * (1 + x + y) for p, x, y in zip(history[-1], noise, drift)]
            )
            writer.writerow([day, *history[-1]])
            if t == 121:
                split = str(day)
    return split
