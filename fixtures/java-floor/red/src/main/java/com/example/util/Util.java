package com.example.util;

import com.example.api.Api;

public final class Util {
    public static int value() {
        return 1;
    }

    public static int viaApi() {
        return Api.value();
    }
}
