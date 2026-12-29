# Compute unit diff

| Case | Before | After | Change | Instructions | Syscalls | Forfeited |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| short | 1813 | 1844 | +1.7% | +31 | +0 | +0 |
| long | 3180 | 4616 | +45.2% | +1280 | +156 | +0 |
| empty | 194 | 194 | no change | +0 | +0 | +0 |

## short

### What changed

Units spent in the frame itself, without its callees.

| Change | Before | After | Calls | Kind | Frame |
| ---: | ---: | ---: | ---: | --- | --- |
| +30 | 27 | 57 | 1 | function | `regress::checksum` |
| +2 | 287 | 289 | 1 | program | `program` |
| -1 | 3 | 2 | 1 | function | `regress::log_input` |

### Call tree

Units including callees. Frames below an unchanged one are left out.

```text
   before     after    change  frame
     1813      1844       +31  program
     1282      1282        +0    regress::notify
      103       102        -1    regress::log_input
      100       100        +0      sol_log_
      100       100        +0    sol_set_return_data
       27        57       +30    regress::checksum
       10        10        +0    <alloc::rc::Rc<core::cell::RefCell<&mut [u8]>>>::drop_slow
        4         4        +0    regress::unchanged
```

## long

- **Warning:** the builds do not behave the same, different logs

### What changed

Units spent in the frame itself, without its callees.

| Change | Before | After | Calls | Kind | Frame |
| ---: | ---: | ---: | ---: | --- | --- |
| +1285 | 1282 | 2567 | 1 | function | `regress::checksum` |
| +156 | 100 | 256 | 1 | syscall | `sol_log_` |
| -7 | 9 | 2 | 1 | function | `regress::log_input` |
| +2 | 393 | 395 | 1 | program | `program` |

### Call tree

Units including callees. Frames below an unchanged one are left out.

```text
   before     after    change  frame
     3180      4616     +1436  program
     1282      2567     +1285    regress::checksum
     1282      1282        +0    regress::notify
      109       258      +149    regress::log_input
      100       256      +156      sol_log_
      100       100        +0    sol_set_return_data
       10        10        +0    <alloc::rc::Rc<core::cell::RefCell<&mut [u8]>>>::drop_slow
        4         4        +0    regress::unchanged
```

## empty

- **Warning:** before failed: Error processing Instruction 0: invalid instruction data
- **Warning:** after failed: Error processing Instruction 0: invalid instruction data

No frame changed.
