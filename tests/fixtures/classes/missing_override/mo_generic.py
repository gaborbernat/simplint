from typing import Generic, TypeVar

from mo_base import MoBase

T = TypeVar("T")


class MoLoader(Generic[T]):
    def load(self) -> T | None:
        return None


class MoIniLoader(MoBase, MoLoader[str]):
    def load(self) -> str:
        return ""


print(MoIniLoader)
