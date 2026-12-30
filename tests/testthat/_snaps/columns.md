# a read that fails while batches are converted is an R error

    Code
      read_sav("cut.sav", threads = 2)
    Condition
      Error in `read_sav()`:
      ! 'cut.sav' ends too early.
      i It may be damaged, or not have been copied or downloaded completely.

