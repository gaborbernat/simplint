import atexit


@atexit.register
def flush() -> None:
    print("bye")
