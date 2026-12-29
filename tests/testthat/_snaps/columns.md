# a read that fails while batches are converted is an R error

    Code
      read_sav("cut.sav", threads = 2)
    Condition
      Error in `read_sav()`:
      ! Can't read 'cut.sav'.
      Caused by error:
      ! the file ends too early; it may be truncated or damaged

