package main

import (
	"fmt"
	"math"
)

func step(value, index int64) int64 {
	// The identical recurrence is nonnegative. Preserve checked addition and multiplication.
	if value > math.MaxInt64/3 {
		panic("multiply overflow")
	}
	x := value * 3
	if x > math.MaxInt64-index {
		panic("add overflow")
	}
	return ((x + index) << 1) % 1000003
}
func main() {
	var value int64 = 1
	for i := int64(0); i < 20000000; i++ {
		value = step(value, i)
	}
	fmt.Println(value)
}
