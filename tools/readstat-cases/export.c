/* Writes the test files of ReadStat's own test suite (`src/test/test_list.h`)
 * to a directory, and what is in them, as its tests expect it, to
 * `cases.json` there. See make.sh.
 *
 * The files are written by ReadStat's write_file_to_buffer(), as its tests do,
 * except that those without a timestamp get a fixed one, so that the output is
 * always the same. */

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "readstat.h"
#include "readstat_iconv.h"
#include "stata/readstat_dta.h"
#include "test/test_buffer.h"
#include "test/test_buffer_io.h"
#include "test/test_types.h"
#include "test/test_error.h"
#include "test/test_readstat.h"
#include "test/test_read.h"
#include "test/test_sas.h"
#include "test/test_write.h"
#include "test/test_list.h"

static FILE *json;

/* The text is written as JSON does it; bytes over 0x7F stay as they are. */
static void put_string(const char *s) {
    if (s == NULL) {
        fputs("null", json);
        return;
    }
    fputc('"', json);
    for (; *s; s++) {
        unsigned char c = (unsigned char)*s;
        if (c == '"' || c == '\\') {
            fprintf(json, "\\%c", c);
        } else if (c < 0x20) {
            fprintf(json, "\\u%04x", c);
        } else {
            fputc(c, json);
        }
    }
    fputc('"', json);
}

static double number(readstat_value_t value) {
    switch (readstat_value_type(value)) {
        case READSTAT_TYPE_INT8: return readstat_int8_value(value);
        case READSTAT_TYPE_INT16: return readstat_int16_value(value);
        case READSTAT_TYPE_INT32: return readstat_int32_value(value);
        case READSTAT_TYPE_FLOAT: return readstat_float_value(value);
        default: return readstat_double_value(value);
    }
}

/* A value as [kind, text]: "number", "string", "tagged" (a special missing
 * value, by its letter) or "missing". */
static void put_value(readstat_value_t value, const char *string_refs, int is_ref) {
    if (readstat_value_is_tagged_missing(value)) {
        fprintf(json, "[\"tagged\", \"%c\"]", readstat_value_tag(value));
    } else if (readstat_value_is_system_missing(value)) {
        fputs("[\"missing\", null]", json);
    } else if (is_ref) {
        fputs("[\"string\", ", json);
        put_string(&string_refs[RT_MAX_STRING * readstat_int32_value(value)]);
        fputs("]", json);
    } else if (readstat_value_type(value) == READSTAT_TYPE_STRING) {
        fputs("[\"string\", ", json);
        put_string(readstat_string_value(value));
        fputs("]", json);
    } else {
        fprintf(json, "[\"number\", \"%a\"]", number(value));
    }
}

static const char *type_name(readstat_type_t type) {
    switch (type) {
        case READSTAT_TYPE_STRING: return "string";
        case READSTAT_TYPE_INT8: return "int8";
        case READSTAT_TYPE_INT16: return "int16";
        case READSTAT_TYPE_INT32: return "int32";
        case READSTAT_TYPE_FLOAT: return "float";
        case READSTAT_TYPE_DOUBLE: return "double";
        case READSTAT_TYPE_STRING_REF: return "string_ref";
    }
    return "unknown";
}

static const char *extension(long format) {
    if (format & RT_FORMAT_DTA) return "dta";
    if (format & RT_FORMAT_SAS7BDAT) return "sas7bdat";
    if (format & RT_FORMAT_SAS7BCAT) return "sas7bcat";
    if (format & RT_FORMAT_XPORT) return "xpt";
    if (format == RT_FORMAT_SAV_COMP_ZLIB) return "zsav";
    if (format == RT_FORMAT_POR) return "por";
    return "sav";
}

static void put_column(rt_test_file_t *file, rt_column_t *column) {
    int is_ref = column->type == READSTAT_TYPE_STRING_REF;
    const char *refs = file->string_refs[0];
    long i;
    fputs("{\"name\": ", json);
    put_string(column->name);
    fputs(", \"label\": ", json);
    put_string(column->label);
    fputs(", \"format\": ", json);
    put_string(column->format);
    fputs(", \"label_set\": ", json);
    put_string(column->label_set);
    fprintf(json, ", \"type\": \"%s\", \"display_width\": %d, \"width\": %d, \"skip_values\": %s",
            type_name(column->type), column->display_width, column->user_width,
            column->skip_value_comparison ? "true" : "false");
    fprintf(json, ", \"measure\": %d, \"alignment\": %d", column->measure, column->alignment);
    fputs(", \"missing_ranges\": [", json);
    for (i=0; i<column->missing_ranges_count; i++) {
        fputs(i ? ", [" : "[", json);
        put_value(column->missing_ranges[i].lo, refs, 0);
        fputs(", ", json);
        put_value(column->missing_ranges[i].hi, refs, 0);
        fputs("]", json);
    }
    fputs("], \"values\": [", json);
    for (i=0; i<file->rows; i++) {
        if (i) fputs(", ", json);
        put_value(column->values[i], refs, is_ref);
    }
    fputs("]}", json);
}

static void put_label_set(rt_label_set_t *set) {
    long i;
    fputs("{\"name\": ", json);
    put_string(set->name);
    fputs(", \"labels\": [", json);
    for (i=0; i<set->value_labels_count; i++) {
        fputs(i ? ", {\"value\": " : "{\"value\": ", json);
        put_value(set->value_labels[i].value, NULL, 0);
        fputs(", \"label\": ", json);
        put_string(set->value_labels[i].label);
        fputs("}", json);
    }
    fputs("]}", json);
}

int main(int argc, char *argv[]) {
    char path[1024];
    if (argc != 2) return 2;
    snprintf(path, sizeof(path), "%s/cases.json", argv[1]);
    if ((json = fopen(path, "wb")) == NULL) return 1;

    int g, t, j, first_case = 1;
    long f;
    rt_buffer_t *buffer = buffer_init();
    fputs("[\n", json);
    for (g=0; g<(int)(sizeof(_test_groups)/sizeof(_test_groups[0])); g++) {
        for (t=0; t<MAX_TESTS_PER_GROUP; t++) {
            rt_test_file_t *file = &_test_groups[g].tests[t];
            if (!(file->label[0] || file->resource_name[0]))
                break;
            if (!file->timestamp.tm_year) {
                file->timestamp.tm_year = 120;
                file->timestamp.tm_mday = 1;
            }
            char label[sizeof(file->label)];
            strcpy(label, file->label);

            fputs(first_case ? "{" : ",\n{", json);
            first_case = 0;
            fprintf(json, "\"id\": \"%02d-%02d\", \"group\": ", g + 1, t + 1);
            put_string(_test_groups[g].label);
            fputs(", \"label\": ", json);
            put_string(file->label);
            fputs(", \"resource\": ", json);
            put_string(file->resource_name);
            fprintf(json, ", \"rows\": %ld, \"write_error\": %d, \"files\": [",
                    file->rows, file->write_error);

            int first_file = 1;
            for (f=RT_FORMAT_DTA_104; f<=RT_FORMAT_XPORT_8; f*=2) {
                if (!(file->test_formats & f))
                    continue;
                char name[64] = "";
                if (!file->resource_name[0]) {
                    buffer->used = 0;
                    readstat_error_t error = write_file_to_buffer(file, buffer, f);
                    strcpy(file->label, label);
                    if (error != file->write_error) {
                        fprintf(stderr, "case %d-%d (%s): %s\n", g + 1, t + 1,
                                file_extension(f), readstat_error_message(error));
                        return 1;
                    }
                    if (error != READSTAT_OK)
                        continue;
                    if (file->unknown_row_count && (f & RT_FORMAT_SAV)) {
                        int32_t unknown = -1;
                        memcpy(&buffer->bytes[80], &unknown, sizeof(unknown));
                    }
                    snprintf(name, sizeof(name), "%02d-%02d-%s.%s", g + 1, t + 1,
                            file_extension(f), extension(f));
                    snprintf(path, sizeof(path), "%s/%s", argv[1], name);
                    FILE *out = fopen(path, "wb");
                    if (out == NULL || fwrite(buffer->bytes, 1, buffer->used, out) != buffer->used)
                        return 1;
                    fclose(out);
                }
                fprintf(json, "%s{\"format\": \"%s\", \"file\": \"%s\"}",
                        first_file ? "" : ", ", file_extension(f), name);
                first_file = 0;
            }

            /* write_file_to_buffer() counts the columns if the test doesn't. */
            fputs("], \"columns\": [", json);
            for (j=0; j<file->columns_count; j++) {
                if (j) fputs(", ", json);
                put_column(file, &file->columns[j]);
            }
            fputs("], \"label_sets\": [", json);
            for (j=0; j<file->label_sets_count; j++) {
                if (j) fputs(", ", json);
                put_label_set(&file->label_sets[j]);
            }
            fputs("]}", json);
        }
    }
    fputs("\n]\n", json);
    fclose(json);
    buffer_free(buffer);
    return 0;
}
