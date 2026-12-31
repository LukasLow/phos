PYTHON ?= python3
.DEFAULT_GOAL := test
.PHONY: test test-plan test-all
test test-plan test-all:
	$(PYTHON) -B .github/local_tests.py $@
