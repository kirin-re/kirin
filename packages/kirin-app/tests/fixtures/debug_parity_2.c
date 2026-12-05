/* A second unit: its own static of a name the first unit's code also uses. */
#define KEEP __attribute__((noinline, used))
struct node { struct node *next; long val; };
static int counter;
KEEP static int bump(int by) { return counter += by; }
KEEP int helper(int x) { return bump(x) + bump(1); }
