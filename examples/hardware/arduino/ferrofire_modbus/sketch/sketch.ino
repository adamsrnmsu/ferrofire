// ferrofire Modbus rig, microcontroller side (STM32U585). The Linux side (python/main.py) is the Modbus server; this sketch only
// samples the pins and drives the outputs it is told to, over the Arduino Bridge.
//   DAC0 is pin A0 (PA4): 12-bit DAC, 0..3.3 V. A0 and A1 are DAC pins, so they are not sampled (reported as 0).
//   A2, A3: analogRead, 12 bits, reference 3.3 V.
//   D2..D5 inputs, D6..D9 outputs. Fail-safe: no `set_out` for 2 s zeroes DAC0 and D6..D9 (the Linux side's watchdog is 1 s).
// PWM fallback (no DAC): build with -DDAC_PWM and put the two-stage RC filter on D10 (see the README).
#include <Arduino_RouterBridge.h>

const int DIN[4] = {2, 3, 4, 5};
const int OUT_PINS[4] = {6, 7, 8, 9};
const unsigned long FAILSAFE_MS = 2000;
const unsigned long PUSH_MS = 2;

volatile int dacCounts = 0;
volatile int doutBits = 0;
volatile unsigned long lastSet = 0;
volatile bool tripped = false;

void apply(int counts, int bits) {
#ifdef DAC_PWM
  analogWrite(10, counts >> 4);  // 8-bit PWM
#else
  analogWrite(A0, counts);
#endif
  for (int i = 0; i < 4; i++) digitalWrite(OUT_PINS[i], (bits >> i) & 1);
}

void set_out(int counts, int bits) {
  if (counts < 0) counts = 0;
  if (counts > 4095) counts = 4095;
  dacCounts = counts;
  doutBits = bits & 0xF;
  lastSet = millis();
  tripped = false;
  apply(dacCounts, doutBits);
}

void setup() {
  analogReadResolution(12);
#ifdef DAC_PWM
  analogWriteResolution(8);  // the PWM fallback writes counts >> 4, an 8-bit duty
#else
  analogWriteResolution(12);
#endif
  for (int i = 0; i < 4; i++) {
    pinMode(DIN[i], INPUT);
    pinMode(OUT_PINS[i], OUTPUT);
  }
  Bridge.begin();
  Bridge.provide_safe("set_out", set_out);
  lastSet = millis();
  apply(0, 0);
}

void loop() {
  static unsigned long lastPush = 0;
  unsigned long now = millis();
  if (!tripped && now - lastSet > FAILSAFE_MS) {
    tripped = true;
    dacCounts = 0;
    doutBits = 0;
    apply(0, 0);
  }
  if (now - lastPush >= PUSH_MS) {
    lastPush = now;
    int bits = 0;
    for (int i = 0; i < 4; i++) bits |= digitalRead(DIN[i]) << i;
    Bridge.notify("inputs", 0, 0, analogRead(A2), analogRead(A3), bits);
  }
}
