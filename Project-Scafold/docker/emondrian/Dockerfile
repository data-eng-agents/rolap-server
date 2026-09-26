# Reference eMondrian instance used purely for compatibility diffing during
# development and in the compatibility test suite (docs/TESTING.md). This
# is NOT part of the rolap product — it exists to capture "what a correct
# XMLA response looks like" for a given MDX query against FoodMart.
FROM tomcat:9-jdk17-temurin

# Remove default webapps to reduce surface area.
RUN rm -rf /usr/local/tomcat/webapps/*

# TODO(Phase 0): download and deploy the eMondrian WAR, plus the MySQL JDBC
# driver, and drop in an emondrian.properties pointing at the
# mysql-foodmart service defined in docker-compose.test.yml.
#
# ADD https://github.com/SergeiSemenkov/emondrian/releases/latest/download/emondrian.war \
#     /usr/local/tomcat/webapps/emondrian.war
# COPY mysql-connector-j-8.x.x.jar /usr/local/tomcat/webapps/emondrian/WEB-INF/lib/
# COPY emondrian.properties /usr/local/tomcat/webapps/emondrian/WEB-INF/

EXPOSE 8080
