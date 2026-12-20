# Keep this file ready for release-specific shrinker rules.

# JLatexMath 通过反射解析/访问类成员，保留字段、构造器与方法名，避免 R8 混淆或裁剪导致公式渲染失效。
-keep class org.scilab.forge.jlatexmath.** { *; }
-keep class ru.noties.jlatexmath.** { *; }
