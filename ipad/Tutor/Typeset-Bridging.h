#include <stddef.h>

typedef struct {
    unsigned char *png;
    size_t len;
    double width;
    double height;
    char *error;
} TtPage;

TtPage tt_typeset(const char *source, const char *root, const char *packages, double width, double size, double scale, const char *ink, const char *muted, const char *accent);
void tt_free(TtPage page);
char *tt_check(const char *source, const char *root, const char *packages);
void tt_free_string(char *text);
