HANDLERS = []


def register(handler):
    HANDLERS.append(handler)
    return handler


def width(name):
    return len(name)


class Plugin:
    def __init_subclass__(cls):
        HANDLERS.append(cls)
