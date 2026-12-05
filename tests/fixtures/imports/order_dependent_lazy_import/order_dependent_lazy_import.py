__lazy_modules__ = ["csv"]

lazy import json
lazy from decimal import (
    Decimal,
)
import csv


def run(code):
    exec(code)
    return json, Decimal, csv
