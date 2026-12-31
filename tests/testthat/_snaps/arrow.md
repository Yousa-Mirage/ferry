# times that Arrow has no value for are null, with a warning

    Code
      data <- stream_data(read_data_arrow("times.sav"))
    Condition <ferry_warning_times_out_of_range>
      Warning in `read_data_arrow()`:
      3 dates or times of 'times.sav' are outside the range of their Arrow type.
      i They are null. A time of day can only be from 0 to 24 hours.
      i In columns `time` (2 values) and `other` (1 value).
      i `ferry::read_data()` reads them as they are.

