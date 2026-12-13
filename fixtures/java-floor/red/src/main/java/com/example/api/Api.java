package com.example.api;

import com.example.core.Core;

public final class Api {
    @SuppressWarnings("all")
    public static int value() {
        return Core.value() + 1;
    }
}
