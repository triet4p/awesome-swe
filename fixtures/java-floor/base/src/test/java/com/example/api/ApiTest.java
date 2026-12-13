package com.example.api;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

public class ApiTest {
    @Test
    void apiValue() {
        assertEquals(3, Api.value());
    }
}
