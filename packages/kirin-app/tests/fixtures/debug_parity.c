/* Debug-info edge cases for tests/debug_parity.rs: what Kirin hands the
 * decompiler from DWARF must read as well as what the engine reads itself. */
#include <stdarg.h>
#include <stddef.h>

#define KEEP __attribute__((noinline, used))

typedef struct { int x, y; } point;
struct node { struct node *next; long val; };
struct tree;
struct forest { struct tree *first; int count; };
struct tree { struct forest kids; const char *name; struct tree *sibling; };
typedef enum { RED, GREEN = 5, BLUE } color;
union value { int i; float f; void *p; };
struct flags { unsigned kind : 3; unsigned mark : 1; unsigned rest : 28; };
struct __attribute__((packed)) packed { char c; int i; short s; };
struct flex { int n; int items[]; };
struct callbacks { int (*cmp)(const void *, const void *); void (*done)(void); };
struct outer {
    struct { int a; int b; } x[2];
    struct { int c; int d; } y[2];
    union { int u; float v; };
};
struct big { long a, b, c, d; };
typedef int (*binary_op)(int, int);
struct config { const char *name; volatile int level; color shade; binary_op op; };
typedef unsigned char byte;
typedef byte digest[16];

struct config config = { "x", 1, GREEN, 0 };
static int counter;
point origin = { 0, 0 };
struct node *head;
int table[16];
const char *names[] = { "a", "b" };
digest last_digest;
struct outer regs;

KEEP point make_point(int x, int y) { point p = { x, y }; return p; }
KEEP int manhattan(point a, point b) { return (a.x - b.x) + (a.y - b.y); }
KEEP struct big make_big(long a) { struct big b = { a, a + 1, a + 2, a + 3 }; return b; }
KEEP long sum(struct node *list) {
    long total = 0;
    for (; list; list = list->next) total += list->val;
    return total;
}
KEEP int count_trees(struct forest *f) {
    int n = 0;
    for (struct tree *t = f->first; t; t = t->sibling) n += 1 + count_trees(&t->kids);
    return n;
}
KEEP const char *color_name(color c) {
    switch (c) { case RED: return "red"; case GREEN: return "green"; default: return "blue"; }
}
KEEP float as_float(union value v) { return v.f; }
KEEP unsigned flag_kind(struct flags *f) { return f->kind + f->mark; }
KEEP int packed_i(struct packed *p) { return p->i + p->s; }
KEEP int flex_sum(struct flex *f) { int s = 0; for (int i = 0; i < f->n; i++) s += f->items[i]; return s; }
KEEP int call_cmp(struct callbacks *cb, const void *a, const void *b) {
    int r = cb->cmp(a, b);
    if (cb->done) cb->done();
    return r;
}
KEEP unsigned outer_d(struct outer *o) { return o->y[1].d + o->x[0].a + o->u; }
KEEP int add_all(int count, ...) {
    va_list ap; va_start(ap, count);
    int total = 0;
    while (count-- > 0) total += va_arg(ap, int);
    va_end(ap);
    return total;
}
KEEP int old_style(a, b) int a; char *b; { return a + b[0]; }
KEEP static int bump(void) { return ++counter; }
KEEP int use_globals(void) {
    return config.level + table[3] + origin.x + (head ? (int)head->val : 0) + names[1][0]
        + last_digest[2] + regs.y[0].c + config.op(1, 2);
}
KEEP double scale(double v, float by) { return v * by; }
KEEP byte first_byte(const digest d) { return d[0]; }
KEEP void caller(struct node *list, struct callbacks *cb) {
    point p = make_point(1, 2);
    struct big b = make_big(sum(list));
    table[0] = manhattan(p, origin) + (int)b.d + add_all(3, 1, 2, 3) + bump();
    table[1] = call_cmp(cb, &p, &origin) + old_style(1, "z") + (int)scale(2.0, 3.0f);
    names[0] = color_name(BLUE);
}
int helper(int);
void _start(void) { caller(head, 0); helper(use_globals()); for (;;) {} }
