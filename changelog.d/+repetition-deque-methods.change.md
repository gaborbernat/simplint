[`shared-mutable-repetition`](../src/rules/logic/shared_mutable_repetition.md) (SMP539) also reports a repeated element
changed through `popleft`, `rotate` or `move_to_end`, as in `queues = [deque()] * 3` followed by `queues[0].rotate(1)`.
