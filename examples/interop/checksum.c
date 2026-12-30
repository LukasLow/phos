#include <stdint.h>

int64_t calc_checksum(const char *text) {
    if (!text) return -1;
    int64_t sum = 0;
    for (int64_t i = 0; text[i] != '\0'; i++) {
        sum += (unsigned char)text[i];
    }
    return sum;
}
