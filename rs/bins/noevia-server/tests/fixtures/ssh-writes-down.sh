#!/bin/sh
# A test's stand-in for `ssh`: whatever it is told lands beside the name it was called by.
cat > "$(dirname "$0")/heard"
