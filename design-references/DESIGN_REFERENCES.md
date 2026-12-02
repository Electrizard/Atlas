Atlas — Design References

This document explains the visual references provided for Atlas. The accompanying images are intended to communicate the design direction, visual preferences, and specific interface elements that should influence the application.

These references are inspiration, not templates to copy. Create an original, cohesive interface that combines the strongest aspects of each reference while prioritizing Atlas's functionality and usability.

1. Overall Dashboard — Monera Finance Dashboard

Image: monera-dashboard.png

Source: https://dribbble.com/shots/27029695-Finance-Analytics-Dashboard-UI-Design-Monera

What I Like

Premium, modern dark appearance.

Restrained color palette that doesn't rely on excessive gradients or glowing effects.

Good balance between information density and whitespace.

Clean organization of different dashboard sections.

Consistent typography and spacing.

Visualizations and data feel integrated into the interface rather than decorative.

How to Apply This to Atlas

Use this as the primary reference for the application's overall visual identity, particularly the main dashboard.

Atlas should feel like a professionally designed desktop application rather than a generic web-based SaaS dashboard.

Apply its visual language to:

Main dashboard layout.

Navigation and sidebar styling.

Typography and hierarchy.

Spacing and alignment.

Data presentation.

General component styling.

Do not copy its financial dashboard layout or introduce irrelevant cards and charts. Atlas should organize information around filesystem management and storage intelligence.

2. AI Assistant — AI Dashboard Design

Image: ai-dashboard.png

Source: https://dribbble.com/shots/26983160-AI-Dashboard-Design

What I Like

Clean, sophisticated dark interface.

Subtle blue accents.

Modern appearance without excessive visual effects.

Good presentation of AI-related information.

Polished layout and attention to detail.

How to Apply This to Atlas

Use this reference primarily when designing Atlas's AI assistant experience.

The AI assistant should feel like an integrated part of the application, not a generic chatbot pasted into a file manager.

Consider this visual direction for:

AI assistant interface.

Conversation history.

AI-generated explanations and recommendations.

File organization proposals.

Suggested actions and approval interfaces.

AI activity and operation status.

The AI should be able to present structured information clearly. For example, when recommending how to organize a Downloads folder, it should display proposed folders, affected files, and planned actions in an easy-to-review format.

Avoid copying the exact dashboard layout or using generic chatbot design patterns.

3. Storage Visualization — WinDirStat Treemap

Image: windirstat-treemap.png

Source: https://windowsforum.com/news/windirstat-review-treemap-to-find-whats-eating-disk-space-in-windows.419672/

What I Like

The treemap provides an intuitive visual representation of disk usage.

Each rectangle represents a file, with its area proportional to its size.

Colors distinguish different file types.

It makes unusually large files and directories immediately noticeable.

Users can visually explore storage usage instead of relying entirely on lists and numbers.

How to Apply This to Atlas

The treemap should be one of Atlas's primary storage visualizations.

Preserve the fundamental functionality while creating a significantly more polished and modern implementation.

Desired functionality:

Each file is represented by a rectangle.

Rectangle area corresponds to file size.

Colors distinguish file types or categories.

Hovering over a rectangle displays useful file information.

Clicking a rectangle allows the user to inspect the file.

Users can navigate into directories and explore their contents.

Users can identify particularly large files and folders.

Filtering and searching should help narrow down the visualization.

Useful information to display on hover or selection:

File name.

Full path.

File size.

File type.

Last modified date.

Important Design Considerations

Do not simply recreate WinDirStat's dated visual appearance.

The underlying visualization is excellent, but Atlas should use a more sophisticated color palette, cleaner typography, refined spacing, and smooth interactions consistent with the rest of the application.

The treemap should remain readable and useful even when visualizing directories containing thousands of files.

4. File Explorer — Original Design

There is currently no dedicated screenshot reference for the file explorer.

This is intentional. Design an original file browsing experience that fits Atlas's overall visual identity rather than copying Windows File Explorer.

Desired Direction

The file explorer should feel:

Modern and minimal.

Efficient and information-dense.

Easy to navigate.

Consistent with the rest of Atlas.

More polished than a default operating-system file browser.

Desired Interface Elements

Sidebar for navigating folders and locations.

Breadcrumb navigation showing the current directory.

Search functionality.

File and folder listing.

Sorting by name, size, type, and modification date.

Filtering and grouping.

Grid and list views where appropriate.

File metadata and preview capabilities.

Context menus for file operations.

Multi-selection and bulk actions.

Prioritize usability and efficient file management over visual decoration.

The file explorer should not feel like a separate application. It should share the same design system, typography, colors, spacing, and interaction patterns as the dashboard and AI assistant.

Overall Design Direction

The references above should be combined into one cohesive visual identity.

Visual Style

Dark-first interface.

Charcoal and graphite backgrounds rather than pure black everywhere.

Restrained accent colors, particularly muted blue.

Clean, modern typography.

Consistent spacing and alignment.

Subtle borders and separators.

Carefully designed hover, selection, and focus states.

Smooth but restrained animations.

High-quality data visualizations.

Appropriate information density for a desktop application.

The application should feel premium, technical, and professional without sacrificing usability.

Avoid

I particularly want to avoid the generic AI-generated SaaS dashboard aesthetic.

Avoid:

Excessive gradients and glowing effects.

Bright, saturated colors everywhere.

Giant headings that waste screen space.

Excessive rounded cards and containers.

Decorative icons that serve no purpose.

Unnecessary whitespace.

Too many nested panels.

Repetitive card-based layouts.

Generic AI chatbot styling.

Visual complexity that makes the application harder to use.

Do not add visual elements just to make the interface look more impressive. Every component should have a functional purpose.

Design Priorities

When making design decisions, prioritize the following:

Usability: The application must be intuitive and efficient to use.

Consistency: All sections should feel like parts of the same application.

Visual quality: The interface should feel professionally designed and polished.

Information hierarchy: Important information should be easy to identify without overwhelming the user.

Functionality: Visual decisions should support the actual purpose of Atlas.

Final Instructions

Study all accompanying reference images and this document before implementing the frontend.

Use the references to understand the visual direction, not as strict templates.

Create an original design system for Atlas, including:

Color palette.

Typography.

Spacing system.

Component styling.

Navigation patterns.

Interaction states.

Visualization styling.

Apply this design system consistently throughout the application.

If a reference conflicts with usability or the functional requirements of Atlas, prioritize usability and functionality.

The final result should feel like a cohesive, premium Windows desktop application rather than a collection of separately designed screens.