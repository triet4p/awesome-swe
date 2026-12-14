package com.example.probe;

public final class Probe {
  public static void run() {
    new IllegalStateException(label());
  }

  private static String label() {
    return "boom";
  }
}
