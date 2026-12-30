# a compressed SPSS file with fewer rows than it records is an error, like haven

    Code
      read_sav(path)
    Condition
      Error in `read_sav()`:
      ! 'few.sav' has fewer rows than the 11 it should have.
      i It may be damaged, or not have been copied or downloaded completely.

---

    Code
      read_sav(path)
    Condition
      Error in `read_sav()`:
      ! 'few.zsav' has fewer rows than the 11 it should have.
      i It may be damaged, or not have been copied or downloaded completely.

# an SPSS portable file with other variables than it records is an error, like haven

    Code
      read_por(path)
    Condition
      Error in `read_por()`:
      ! '6-variables.por' is damaged, or isn't a valid SPSS portable file.
      i If other software can read it, please report this at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

---

    Code
      read_por(path)
    Condition
      Error in `read_por()`:
      ! '8-variables.por' is damaged, or isn't a valid SPSS portable file.
      i If other software can read it, please report this at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

