// Forced into every compile of the Windows probe (build.ps1, /FI).
//
// Qt 5.9 headers wrap raw pointers in stdext::make_checked_array_iterator
// and stdext::make_unchecked_array_iterator, which the MSVC standard library
// removed (Visual Studio 2022 17.x on the CI runners). The probe is built
// against Qt 5.9 so that it loads into every newer Qt 5 (crates/guiro-probe/
// src/builds.rs); these stand-ins return the pointer itself. The real <iterator>
// comes first, so where the library still has stdext it is untouched: only Qt's
// uses below are renamed.
#pragma once
#include <cstddef>
#include <iterator>

namespace guiro_stdext {
template <class T>
T *make_checked_array_iterator(T *p, std::size_t, std::size_t = 0) { return p; }
template <class T>
T *make_unchecked_array_iterator(T *p) { return p; }
} // namespace guiro_stdext

#define stdext guiro_stdext
