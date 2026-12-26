// Volatile accesses keep the scalar traversal visible at both optimization levels.
typedef unsigned long Word;
typedef struct { Word key, value; } Entry;

Word lookup_pair(const Entry *table, Word tag) {
    const Entry *entry = table + ((tag >> 7) & 15);
    return entry->key ^ (entry->value + tag);
}

Word adjust(volatile Entry *table, Word count) {
    Word result = 0;
    for (Word i = 0; i < count; ++i) {
        result += table[i].key;
        table[i].value = result;
    }
    return result;
}

Word reverse_total(const volatile Word *values, Word count) {
    Word result = 0;
    while (count) {
        result = (result ^ values[--count]) + 19;
    }
    return result;
}
