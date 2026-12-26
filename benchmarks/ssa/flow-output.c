float _arm_diamond(float input0, float input1) {
    float joined1;
    if (input0 < input1) {
        joined1 = (input0 + input1);
    } else {
        joined1 = (input0 - input1);
    }
    return (joined1 * joined1);
}

float _arm_edge(float input0, float input1) {
    float joined1;
    if (input0 >= input1) {
        joined1 = input0;
    } else {
        joined1 = (-input1);
    }
    return (joined1 + input1);
}

float _arm_snapshot(float input0, float input1) {
    return (input0 < input1 ? (-input0) : input1);
}

float _arm_loop(float input0, float input1) {
    float value2;
    float value3;
    float joined1;
    float joined2;
    joined1 = input0;
    joined2 = input1;
    while ((value2 = (joined1 + 1.0f)), (value3 = (joined2 - 1.0f)), !(!(value3 > 0.0f))) {
        joined1 = value2;
        joined2 = value3;
    }
    return value2;
}

float _arm_nested(float input0, float input1) {
    float value4;
    float joined1;
    float joined2;
    float joined3;
    float joined4;
    joined1 = input0;
    joined4 = input1;
    while (1) {
        if (joined1 < 0.0f) {
            { __typeof__(joined2) uda_tmp0 = (joined1 + 1.0f); __typeof__(joined3) uda_tmp1 = joined4; joined2 =
                uda_tmp0; joined3 = uda_tmp1; }
        } else {
            { __typeof__(joined2) uda_tmp0 = (joined1 - 1.0f); __typeof__(joined3) uda_tmp1 = joined4; joined2 =
                uda_tmp0; joined3 = uda_tmp1; }
        }
        value4 = (joined3 - 1.0f);
        if (!(value4 > 0.0f)) return joined2;
        joined1 = joined2;
        joined4 = value4;
    }
}

float _arm_chain(float input0, float input1) {
    return ((input0 * input1) / (input0 - input1));
}

float _arm_reuse(float input0, float input1) {
    float value1;
    value1 = (input0 - input1);
    return (value1 * value1);
}

float _arm_cc_eq(float input0, float input1) {
    return (input0 == input1 ? 1.0f : -1.0f);
}

float _arm_cc_ne(float input0, float input1) {
    return (input0 != input1 ? 1.0f : -1.0f);
}

float _arm_cc_mi(float input0, float input1) {
    return (input0 < input1 ? 1.0f : -1.0f);
}

float _arm_cc_pl(float input0, float input1) {
    return (!(input0 < input1) ? 1.0f : -1.0f);
}

float _arm_cc_vs(float input0, float input1) {
    return (__builtin_isunordered(input0, input1) ? 1.0f : -1.0f);
}

float _arm_cc_vc(float input0, float input1) {
    return (!__builtin_isunordered(input0, input1) ? 1.0f : -1.0f);
}

float _arm_cc_hi(float input0, float input1) {
    return (!(input0 <= input1) ? 1.0f : -1.0f);
}

float _arm_cc_ls(float input0, float input1) {
    return (input0 <= input1 ? 1.0f : -1.0f);
}

float _arm_cc_ge(float input0, float input1) {
    return (input0 >= input1 ? 1.0f : -1.0f);
}

float _arm_cc_lt(float input0, float input1) {
    return (!(input0 >= input1) ? 1.0f : -1.0f);
}

float _arm_cc_gt(float input0, float input1) {
    return (input0 > input1 ? 1.0f : -1.0f);
}

float _arm_cc_le(float input0, float input1) {
    return (!(input0 > input1) ? 1.0f : -1.0f);
}

float _arm_cc_lo(float input0, float input1) {
    return (input0 < input1 ? 1.0f : -1.0f);
}

float _arm_cc_hs(float input0, float input1) {
    return (!(input0 < input1) ? 1.0f : -1.0f);
}

float _x64_diamond(float input0, float input1) {
    float joined1;
    if (input1 > input0) {
        joined1 = (input0 + input1);
    } else {
        joined1 = (input0 - input1);
    }
    return (joined1 * joined1);
}

float _x64_edge(float input0, float input1) {
    float joined1;
    if (input0 >= input1) {
        joined1 = input0;
    } else {
        joined1 = input1;
    }
    return (joined1 + input1);
}

float _x64_chain(float input0, float input1) {
    return ((input0 * input1) / (input0 - input1));
}

float _x64_cc_e(float input0, float input1, float input2, float input3) {
    float joined1;
    if (!(__builtin_islessgreater(input0, input1))) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_ne(float input0, float input1, float input2, float input3) {
    float joined1;
    if (__builtin_islessgreater(input0, input1)) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_a(float input0, float input1, float input2, float input3) {
    float joined1;
    if (input0 > input1) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_ae(float input0, float input1, float input2, float input3) {
    float joined1;
    if (input0 >= input1) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_b(float input0, float input1, float input2, float input3) {
    float joined1;
    if (!(input0 >= input1)) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_be(float input0, float input1, float input2, float input3) {
    float joined1;
    if (!(input0 > input1)) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_p(float input0, float input1, float input2, float input3) {
    float joined1;
    if (__builtin_isunordered(input0, input1)) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}

float _x64_cc_np(float input0, float input1, float input2, float input3) {
    float joined1;
    if (!__builtin_isunordered(input0, input1)) {
        joined1 = input2;
        return joined1;
    } else {
        joined1 = input3;
        return joined1;
    }
}
