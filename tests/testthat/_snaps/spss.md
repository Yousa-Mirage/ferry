# a compressed SPSS file with fewer rows than it records is an error, like haven

    Code
      read_sav(path)
    Condition
      Error in `read_sav()`:
      ! Can't read 'few.sav'.
      Caused by error:
      ! Parse error: expected 11 rows (as the header records), found 10; the file may be truncated or damaged

---

    Code
      read_sav(path)
    Condition
      Error in `read_sav()`:
      ! Can't read 'few.zsav'.
      Caused by error:
      ! Parse error: expected 11 rows (as the header records), found 10; the file may be truncated or damaged

# an SPSS portable file with other variables than it records is an error, like haven

    Code
      read_por(path)
    Condition
      Error in `read_por()`:
      ! Can't read '6-variables.por'.
      Caused by error:
      ! Parse error: POR: expected 6 variables (as the header records), found 7

---

    Code
      read_por(path)
    Condition
      Error in `read_por()`:
      ! Can't read '8-variables.por'.
      Caused by error:
      ! Parse error: POR: expected 8 variables (as the header records), found 7

